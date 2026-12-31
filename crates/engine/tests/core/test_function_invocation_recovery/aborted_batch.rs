//! One call stops the batch. The others that finished keep their real results.

use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Session, Tool, ToolCall, ToolError, from_fn};
use agent_framework_testkit::{FakeClient, TestAgent, answer, recorded, recorded_results};
use serde_json::json;
use tokio::sync::Notify;

use super::{ABORT_RESULT, IN_JSON, assert_failed, call, failure, gives};

fn real(call_id: &str, text: &str) -> (String, String, Option<String>) {
    (call_id.to_owned(), text.to_owned(), None)
}

#[tokio::test]
async fn test_failed_batch_keeps_completed_sibling_result() {
    for (is_streamed, is_parallel) in [(false, true), (false, false), (true, true), (true, false)] {
        let done = Arc::new(Notify::new());
        let schema = json!({"type": "object", "properties": {}});
        let signal = Arc::clone(&done);
        let fast = Tool::with_schema("fast_tool", "", schema.clone(), move |_: JsonMap, _| {
            signal.notify_one();
            std::future::ready("fast-real")
        });
        let boom = Tool::with_schema("boom_tool", "", schema, move |_: JsonMap, _| {
            let done = Arc::clone(&done);
            async move {
                if is_parallel {
                    done.notified().await;
                }
                Err::<String, _>(ToolError::Abort(failure("boom")))
            }
        });
        let batch = vec![call("c_fast", "fast_tool"), call("c_boom", "boom_tool")];
        let client = FakeClient::new([answer(batch)]);
        let agent = TestAgent::with_history(&client, &[fast, boom])
            .config(|config| config.is_parallel = is_parallel);
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "boom");

        let recorded = recorded(&session);
        let roles: Vec<_> = recorded.iter().map(|one| one.role.as_str()).collect();
        assert_eq!(roles, ["assistant", "tool"]);
        let aborted = (
            "c_boom".to_owned(),
            ABORT_RESULT.to_owned(),
            Some(IN_JSON.to_owned()),
        );
        let expected = [real("c_fast", "fast-real"), aborted];
        assert_eq!(recorded_results(&session), expected);
    }
}

#[tokio::test]
async fn test_concurrent_batch_keeps_real_results_of_every_failing_call() {
    for is_streamed in [false, true] {
        // Both tools end before the first check fails, so both checks fail.
        let both = Arc::new(tokio::sync::Barrier::new(2));
        let check = from_fn(move |call: &mut ToolCall, next| {
            let both = Arc::clone(&both);
            Box::pin(async move {
                next.run(call).await?;
                both.wait().await;
                Err(ToolError::Abort(failure("post-check failed")))
            })
        });
        let tools = [gives("tool_a", "result-a"), gives("tool_b", "result-b")];
        let batch: Vec<Content> = vec![call("c_a", "tool_a"), call("c_b", "tool_b")];
        let client = FakeClient::new([answer(batch)]);
        let agent = TestAgent::with_history(&client, &tools).tool(check);
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "post-check failed");
        let expected = [real("c_a", "result-a"), real("c_b", "result-b")];
        assert_eq!(recorded_results(&session), expected);
    }
}
