//! A tool or a middleware ends the run.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, Tool, ToolCall, ToolError, from_fn};
use agent_framework_testkit::{FakeClient, TestAgent, answer, contents, describe, say};

use super::{call, calls, gives, signals};

#[tokio::test]
async fn test_termination_with_plain_result_ends_the_run() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "quick_tool"), say("model-called-again")]);
        let stop = from_fn(|_: &mut ToolCall, _| {
            let result = Some(vec![Content::text("plain stop")]);
            Box::pin(std::future::ready(Err(ToolError::EndRun(result))))
        });
        let agent = TestAgent::new(&client, &[gives("quick_tool", "unused")]).tool(stop);
        let played = agent.run(&Session::new(), ["go"], is_streamed).await;
        assert_eq!(client.calls(), 1);
        let expected = ["assistant:function_call:c1", "tool:function_result:c1"];
        assert_eq!(describe(&played.response().messages), expected);
    }
}

#[tokio::test]
async fn test_tool_body_termination_ends_the_run_with_or_without_function_middleware() {
    let ends = [(Some("plain stop"), "plain stop"), (None, "")];
    for is_streamed in [false, true] {
        for has_middleware in [false, true] {
            for (result, expected) in ends {
                let tool: Tool = signals("quick_tool", move || {
                    ToolError::EndRun(result.map(|text| vec![Content::text(text)]))
                });
                let issued = call("c1", "quick_tool").with_property("trace", "kept");
                let client = FakeClient::new([answer(vec![issued]), say("model-called-again")]);
                let mut agent = TestAgent::new(&client, &[tool]);
                if has_middleware {
                    agent = agent.tool(from_fn(|call: &mut ToolCall, next| {
                        Box::pin(async move { next.run(call).await })
                    }));
                }
                let played = agent.run(&Session::new(), ["go"], is_streamed).await;
                assert_eq!(client.calls(), 1);
                let messages = &played.response().messages;
                let shape = ["assistant:function_call:c1", "tool:function_result:c1"];
                assert_eq!(describe(messages), shape);
                let contents = contents(messages);
                let last = contents[1].as_function_result().unwrap();
                assert_eq!(last.text(), expected);
                assert_eq!(last.id, contents[0].as_function_call().unwrap().id);
                assert_eq!(last.exception, None);
                assert_eq!(contents[1].additional_properties["trace"], "kept");
            }
        }
    }
}
