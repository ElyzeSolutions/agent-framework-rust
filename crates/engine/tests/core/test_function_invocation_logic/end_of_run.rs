//! A middleware can end the run after its batch. The model does not answer any more.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{MiddlewareSet, Session, ToolCall, ToolError, ToolMode, from_fn};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{
    FakeClient, Play, answer, kinds, options, results, say, tool, update,
};
use serde_json::json;

use super::{arg, call, empty_call, processed};

const TEXT: &str = "terminated by middleware";

/// Gives a result in the place of the tool with this name, and ends the run.
fn ends_at(name: &'static str) -> MiddlewareSet {
    MiddlewareSet::new().with_tool(from_fn(move |call: &mut ToolCall, next| {
        Box::pin(async move {
            if call.tool().name() != name {
                return next.run(call).await;
            }
            call.output = Some(vec![Content::text(TEXT)]);
            Err(ToolError::EndRun(None))
        })
    }))
}

#[tokio::test]
async fn test_terminate_loop_single_function_call() {
    let tool = tool("test_function", &["arg1"], processed);
    let client = FakeClient::new([
        answer(vec![call("1", "test_function", "value1")]),
        say("done"),
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let answer = play
        .middleware(ends_at("test_function"))
        .whole()
        .await
        .unwrap();
    assert_eq!((tool.call_count(), client.calls()), (0, 1));
    assert_eq!(answer.end, RunEnd::EndedByTool);
    let messages = &answer.response.messages;
    assert_eq!(messages.len(), 2);
    assert_eq!(kinds(messages), ["function_call", "function_result"]);
    assert_eq!(messages[1].role.as_str(), "tool");
    assert_eq!(results(messages), [("1", TEXT)]);
    assert_eq!(
        messages[1].contents[0].additional_properties,
        JsonMap::new()
    );
}

#[tokio::test]
async fn test_terminate_loop_multiple_function_calls_one_terminates() {
    let normal = tool("normal_function", &["arg1"], |arguments| {
        format!("Normal {}", arg(arguments, "arg1"))
    });
    let last = tool("terminating_function", &["arg1"], processed);
    let calls = vec![
        call("1", "normal_function", "value1"),
        call("2", "terminating_function", "value2"),
    ];
    let client = FakeClient::new([answer(calls), say("done")]);
    let play = Play::new(&client, options(&[normal.clone(), last.clone()]));
    let answer = play
        .middleware(ends_at("terminating_function"))
        .whole()
        .await
        .unwrap();
    assert_eq!((normal.call_count(), last.call_count()), (1, 0));
    assert_eq!(client.calls(), 1);
    let messages = &answer.response.messages;
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].contents.len(), 2);
    assert_eq!(
        results(&messages[1..]),
        [("1", "Normal value1"), ("2", TEXT)]
    );
    assert!(
        messages[1]
            .contents
            .iter()
            .all(|result| result.additional_properties.is_empty())
    );
}

#[tokio::test]
async fn test_terminate_loop_streaming_single_function_call() {
    let tool = tool("test_function", &["arg1"], processed);
    let client = FakeClient::new([
        vec![update(vec![call("1", "test_function", "value1")])],
        vec![update(vec![Content::text("done")])],
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let played = play.middleware(ends_at("test_function")).stream().await;
    assert_eq!((tool.call_count(), client.calls()), (0, 1));
    assert_eq!(played.updates.len(), 2);
    assert_eq!(played.kinds(), ["function_call", "function_result"]);
    let shown = &played.updates[1].contents[0];
    assert_eq!(shown.as_function_result().unwrap().text(), TEXT);
    assert_eq!(shown.additional_properties, JsonMap::new());
}

#[tokio::test]
async fn test_middleware_termination_settles_real_results_on_service_conversation() {
    for is_streamed in [false, true] {
        let steps: Arc<Mutex<Vec<&str>>> = Arc::default();
        let log = Arc::clone(&steps);
        let middleware =
            MiddlewareSet::new().with_tool(from_fn(move |call: &mut ToolCall, next| {
                let log = Arc::clone(&log);
                Box::pin(async move {
                    log.lock().unwrap().push("before");
                    next.run(call).await?;
                    log.lock().unwrap().push("after");
                    Err(ToolError::EndRun(None))
                })
            }));
        let tool = tool("completed_tool", &[], |_| "real-tool-result".to_owned());
        let mut first = answer(vec![empty_call("call", "completed_tool")]);
        first.conversation_id = Some("service-thread".to_owned());
        let mut settled = say("settled");
        settled.conversation_id = Some("settled-thread".to_owned());
        let client = FakeClient::new([first, settled]);
        let session = Session::new();
        let mut options = options(std::slice::from_ref(&tool));
        options.store = Some(true);
        let play = Play::new(&client, options)
            .session(&session)
            .middleware(middleware);
        let played = play.run(is_streamed).await;
        let requests = client.requests();
        assert_eq!((requests.len(), tool.call_count()), (2, 1));
        assert_eq!(*steps.lock().unwrap(), ["before", "after"]);
        let choice = requests[1].options.tool_choice.as_ref().unwrap();
        assert_eq!(choice.mode(), ToolMode::None);
        assert_eq!(
            results(requests[1].messages.visible()),
            [("call", "real-tool-result")]
        );
        // The caller does not see the text of the settlement.
        assert_eq!(
            kinds(&played.response().messages),
            ["function_call", "function_result"]
        );
        assert_eq!(
            results(&played.response().messages),
            [("call", "real-tool-result")]
        );
        assert_eq!(session.service_id(), Some(json!("settled-thread")));
    }
}
