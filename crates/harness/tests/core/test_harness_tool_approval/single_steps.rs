//! The middleware around a stream that the test makes.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContinuationToken, FinishReason, OperationState,
    Raw, Role,
};
use agent_framework_core::{
    AgentContext, AgentExt as _, AgentStream, Middleware, MiddlewareSet, from_fn,
};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::{in_time, update};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use crate::talk::{Talk, count, empty_call, guarded};

/// A stream of these updates.
pub fn stream(updates: Vec<AgentResponseUpdate>) -> AgentStream {
    let updates = futures_util::stream::iter(updates.into_iter().map(Ok));
    AgentStream::from_updates(updates, AgentResponse::from_updates)
}

fn inner(
    reply: impl Fn() -> AgentStream + Send + Sync + 'static,
) -> impl Middleware<AgentContext> + 'static {
    from_fn(move |context: &mut AgentContext, _| {
        context.reply = Some(reply());
        Box::pin(std::future::ready(Ok(())))
    })
}

fn part(contents: Vec<Content>) -> AgentResponseUpdate {
    let mut update = AgentResponseUpdate::new(contents);
    update.role = Some(Role::ASSISTANT);
    update
}

#[tokio::test]
async fn test_tool_approval_middleware_streams_standalone_user_input_immediately() {
    let request = Content::consent_request("https://example.com/consent");
    let release = Arc::new(Notify::new());
    let (seen, waits) = (request.clone(), Arc::clone(&release));
    let inner = inner(move || {
        let (request, release) = (seen.clone(), Arc::clone(&waits));
        AgentStream::generate(|out| async move {
            out.send(part(vec![request])).await;
            release.notified().await;
            Ok(AgentResponse::default())
        })
    });
    let middleware = MiddlewareSet::new().with_agent(ToolApproval::new());
    let talk = Talk::build(|agent| agent.middleware(middleware.with_agent(inner)));
    let mut stream = talk.agent.run("go").session(&talk.session).stream();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    let requests: Vec<_> = first.user_input_requests().cloned().collect();
    assert_eq!(requests, [request]);
    release.notify_one();
    assert!(in_time(stream.next()).await.is_none());
}

#[tokio::test]
async fn test_tool_approval_middleware_emits_mixed_update_metadata_once() {
    let request = Content::approval_request("guarded", empty_call("guarded", "guarded"));
    let mut one = part(vec![Content::text("note"), request]);
    one.finish_reason = Some(FinishReason::TOOL_CALLS);
    one.continuation_token = Some(ContinuationToken::default());
    one.raw = Raw::new("marker");
    let middleware = MiddlewareSet::new().with_agent(ToolApproval::new());
    let middleware = middleware.with_agent(inner(move || stream(vec![one.clone()])));
    let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
    let played = talk.run("go").await;
    assert_eq!(played.updates.len(), 1);
    assert_eq!(played.kinds(), [["text", "function_approval_request"]]);
    let update = &played.updates[0];
    assert_eq!(update.finish_reason, Some(FinishReason::TOOL_CALLS));
    assert_eq!(
        update.continuation_token,
        Some(ContinuationToken::default())
    );
    assert_eq!(update.raw.get::<&str>(), Some(&"marker"));
}

/// The updates after they went through JSON.
fn restored(updates: &[AgentResponseUpdate]) -> Vec<AgentResponseUpdate> {
    let texts = updates
        .iter()
        .map(|update| serde_json::to_string(update).unwrap());
    texts
        .map(|text| serde_json::from_str(&text).unwrap())
        .collect()
}

#[tokio::test]
async fn test_streaming_filtered_approval_preserves_response_metadata() {
    let stamp = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.change_reply(|reply| {
                reply.map_updates(|mut update| {
                    let mut contents = update.contents.iter();
                    if contents.any(|content| content.as_approval_request().is_some()) {
                        let note = json!({"approval": "retained"});
                        update.additional_properties =
                            Some([("custom".to_owned(), note)].into_iter().collect());
                    }
                    update
                })
            });
            Ok(())
        })
    });
    let tool = guarded("guarded", "Done");
    let approval = ToolApproval::new().approve_if(|_| true);
    let middleware = MiddlewareSet::new().with_agent(approval).with_agent(stamp);
    let talk = Talk::build(|agent| agent.tools(tool.clone()).middleware(middleware));
    let talk = talk.streamed(true);
    talk.calls([empty_call("call_1", "guarded")])
        .says("Finished");
    let played = talk.run("Test").await;
    let joined = AgentResponse::from_updates(restored(&played.updates)).unwrap();
    assert_eq!(
        joined.additional_properties["custom"],
        json!({"approval": "retained"})
    );
    for response in [played.response(), &joined] {
        assert_eq!(count(&response.messages, "function_approval_request"), 0);
        let mut messages = response.messages.iter();
        assert!(messages.all(|message| !message.contents.is_empty()));
    }
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_streaming_buffered_hosted_approval_preserves_continuation() {
    for is_terminal in [false, true] {
        let mut call = empty_call("call_1", "hosted");
        call.as_function_call_mut().unwrap().hosted = true;
        let mut first = update(vec![Content::approval_request("approval_1", call)]);
        let token = [("resume".to_owned(), json!("token"))]
            .into_iter()
            .collect();
        first.continuation_token = Some(ContinuationToken(token));
        first.operation_state = Some(OperationState::InProgress);
        let token = first.continuation_token.clone();
        let mut updates = vec![first];
        if is_terminal {
            let mut last = update(Vec::new());
            last.role = None;
            last.finish_reason = Some(FinishReason::STOP);
            last.operation_state = Some(OperationState::Terminal);
            updates.push(last);
        }
        let middleware = MiddlewareSet::new().with_agent(ToolApproval::new());
        let talk = Talk::build(|agent| {
            let agent = agent.tool_loop(|config| config.is_enabled = false);
            agent.middleware(middleware)
        });
        let talk = talk.streamed(true);
        talk.then(updates);
        let played = talk.run("Test").await;
        let joined = AgentResponse::from_updates(played.updates.clone()).unwrap();
        let again = AgentResponse::from_updates(restored(&played.updates)).unwrap();
        for response in [played.response(), &joined, &again] {
            let (expected, state) = if is_terminal {
                (None, OperationState::Terminal)
            } else {
                (token.clone(), OperationState::InProgress)
            };
            assert_eq!(response.continuation_token, expected);
            assert_eq!(response.operation_state, Some(state));
            assert_eq!(count(&response.messages, "function_approval_request"), 1);
            let mut messages = response.messages.iter();
            assert!(messages.all(|message| !message.contents.is_empty()));
        }
    }
}
