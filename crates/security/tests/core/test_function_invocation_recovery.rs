//! `core/tests/core/test_function_invocation_recovery.py`: the test with the security middleware.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_core::{MiddlewareSet, ToolCall, ToolError, from_fn};
use agent_framework_security::PolicyEnforcer;
use serde_json::json;

use crate::test_security::guard::Guard;
use crate::test_security::secured::{Talk, calls_with};
use crate::test_security::source;

#[tokio::test]
async fn test_arguments_changed_after_security_snapshot_fail_closed() {
    for is_streamed in [false, true] {
        for ends_run in [false, true] {
            let (sink, seen) = source("sink_tool", json!({}), vec![Content::text("sunk")]);
            let change = from_fn(move |call: &mut ToolCall, _| {
                Box::pin(async move {
                    call.arguments.insert("value".into(), "evil".into());
                    let answer = Some(vec![Content::text("stopped")]);
                    if ends_run {
                        return Err(ToolError::EndRun(answer));
                    }
                    call.output = answer;
                    Ok(())
                })
            });
            let client = calls_with("sink_tool", json!({"value": "safe"}));
            let guard = Guard::hiding(PolicyEnforcer::new());
            let set = MiddlewareSet {
                tool: guard.before(change),
                ..MiddlewareSet::default()
            };
            let talk = Talk::new(client).streamed(is_streamed);
            let agent = ChatAgent::builder(talk.client.clone());
            let agent = agent.tools(sink).middleware(set);
            let talk = talk.build(|_| agent);
            let error = talk.try_say("go").await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
            assert_eq!(seen.lock().unwrap().len(), 0);
            assert_eq!(talk.client.calls(), 1);
        }
    }
}
