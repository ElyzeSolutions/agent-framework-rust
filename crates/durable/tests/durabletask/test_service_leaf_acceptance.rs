//! A message counts as taken only when the model answered a request that had it.

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{
    ChatContext, ChatStream, Middleware, MiddlewareFuture, MiddlewareSet, Next,
};
use agent_framework_testkit::{FakeClient, Reply, say, tool, update};
use serde_json::json;

use crate::service::{
    builder, codes, durable, host, kept, request, saved_session, storing, taken, turns,
};
use crate::test_invocation_safety::{call_lookup, failure};

#[derive(Clone, Copy, PartialEq)]
enum Outer {
    /// Answers in the place of the model.
    Cached,
    /// Fails after the model answered.
    FailsLate,
}

impl Middleware<ChatContext> for Outer {
    fn handle<'a>(
        &'a self,
        call: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            if *self == Self::Cached {
                call.reply = Some(ChatStream::from_response(say("cached")));
                return Ok(());
            }
            next.run(call).await?;
            call.response().await?;
            Err(Error::new(ErrorKind::Middleware, "audit failed").into())
        })
    }
}

/// Python counts the message as taken. But the conversation goes on from the old id, so the service does not have the message there,
/// and the caller must be able to send it again.
#[tokio::test]
async fn test_receipt_precedes_real_outer_middleware_audit_failure() {
    let client = storing(FakeClient::new([kept("answer", "S1")]));
    let middleware = MiddlewareSet::new().with_chat(Outer::FailsLate);
    let mut host = host(durable(builder(&client).middleware(middleware)));
    let answer = host.run(request("first", &["A", "B"])).await;
    assert_eq!(codes(&answer), ["Middleware"]);
    assert_eq!(client.calls(), 1);
    assert_eq!(saved_session(&host)["service_session_id"], "S0");
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test]
async fn test_short_circuit_never_reaches_observer_or_claims_completion() {
    let client = storing(FakeClient::new(Vec::<Reply>::new()));
    let middleware = MiddlewareSet::new().with_chat(Outer::Cached);
    let mut host = host(durable(builder(&client).middleware(middleware)));
    let answer = host.run(request("first", &["A", "B"])).await;
    assert_eq!((answer.text().as_str(), client.calls()), ("cached", 0));
    assert_eq!(taken(&host).len(), 0);
}

#[tokio::test]
async fn test_plain_function_loop_observes_each_completed_leaf_without_reconstructing_client() {
    for fails in [false, true] {
        let lookup = tool("lookup", &["key"], |_| "found".to_owned());
        let last = if fails {
            failure("service parent is not visible")
        } else {
            Reply::from(kept("answer-2", "S2"))
        };
        let client = FakeClient::new([Reply::from(call_lookup(Some("S1"))), last]);
        let client = storing(client);
        let mut host = host(durable(builder(&client).tools(vec![lookup])));
        let mut request = request("first", &["A", "B"]);
        request["enable_tool_calls"] = json!(true);
        host.run(request).await;
        assert_eq!(turns(&client), 2);
        assert_eq!(taken(&host), ["occ-A", "occ-B"]);
        let id = if fails { "S1" } else { "S2" };
        assert_eq!(saved_session(&host)["service_session_id"], id);
    }
}

#[tokio::test]
async fn test_failed_provider_does_not_claim_acceptance_or_restart() {
    let client = storing(FakeClient::new([failure("provider failed")]));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("first", &["A", "B"])).await;
    assert_eq!(codes(&answer), ["ChatClient"]);
    assert_eq!((client.calls(), taken(&host).len()), (1, 0));
}

#[tokio::test]
async fn test_partial_stream_is_not_drained_or_accepted() {
    let error = Error::new(ErrorKind::ChatClient, "the connection is gone");
    let part = update(vec![Content::text("partial")]);
    let client = storing(FakeClient::new([Reply::Broken(vec![part], error)]));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("first", &["A", "B"])).await;
    assert_eq!(codes(&answer), ["ChatClient"]);
    assert_eq!((client.calls(), taken(&host).len()), (1, 0));
}
