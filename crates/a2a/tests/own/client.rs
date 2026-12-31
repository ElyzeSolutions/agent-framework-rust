//! The agent that calls another one.

use std::sync::Arc;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2AAgent, A2ASession, RequestMetadata};
use agent_framework_core::types::{AgentResponse, Content, ErrorKind};
use agent_framework_core::{
    Agent as _, AgentContext, AgentStream, RunRequest, Session, StopToken, Values, from_fn,
};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::http::{Reply, Server};
use crate::remote::*;

/// A middleware can look at the request, change the answer, or give one without a call.
#[tokio::test]
async fn a_middleware_stands_around_a_run() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let request = |is_short: bool| {
        let around = from_fn(move |context: &mut AgentContext, next| {
            Box::pin(async move {
                if is_short {
                    let own = crate::fake_agent::assistant(vec![Content::text("From here")]);
                    let answer = AgentResponse::new(vec![own]);
                    context.reply = Some(AgentStream::from_response(answer));
                    return Ok(());
                }
                next.run(context).await
            })
        });
        let mut request = RunRequest::new("Hello");
        request.middleware = request.middleware.with_agent(around);
        request
    };
    let answer = whole(&agent, request(true)).await;
    assert_eq!(answer.text(), "From here");
    assert_eq!(remote.calls().len(), 0);
    remote.add(says("m", "From there"));
    let answer = whole(&agent, request(false)).await;
    assert_eq!(answer.text(), "From there");
}

/// The values with a name and the metadata of the program go together. The program cannot write into the group by accident.
#[tokio::test]
async fn metadata_and_values_go_together() {
    let remote = Remote::default();
    let builder = remote.builder().forward_tool_values(["tenant"]);
    let agent = builder.build().await.unwrap();
    remote.add(says("m", "Done"));
    let own = json!({"trace": "abc", "agent_framework": "mine"});
    let own = RequestMetadata(serde_json::from_value(own).unwrap());
    let request = RunRequest {
        values: Values::new().with_json("tenant", "acme").with(own),
        ..RunRequest::new("Hello")
    };
    whole(&agent, request).await;
    let expected = json!({
        "trace": "abc",
        "agent_framework": {"function_invocation_kwargs": {"tenant": "acme"}},
    });
    assert_eq!(remote.request().metadata, metadata(expected));
}

/// A reader that stops in the middle can still go on with the task.
#[tokio::test]
async fn the_session_knows_the_task_before_the_reader_does() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(chunk("task-1", "a", Part::text("Hel"), false));
    remote.add(chunk("task-1", "a", Part::text("lo"), true));
    let session = Session::new();
    let mut stream = agent.respond(within(&session, "Hello"));
    in_time(stream.next()).await.unwrap().unwrap();
    drop(stream);
    let state = A2ASession::of(&session);
    assert_eq!(state.context_id.as_deref(), Some("ctx"));
    assert_eq!(state.task_id.as_deref(), Some("task-1"));
}

/// An agent at an address that takes the connection and says nothing.
async fn silent() -> (Arc<tokio::net::TcpListener>, A2AAgent) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let agent = A2AAgent::builder().url(url).build().await.unwrap();
    (Arc::new(listener), agent)
}

#[tokio::test]
async fn a_stop_ends_a_run_that_waits() {
    let (listener, agent) = silent().await;
    let stop = StopToken::new();
    let request = RunRequest {
        stop: stop.clone(),
        ..RunRequest::new("Hello")
    };
    let run = tokio::spawn(async move { try_whole(&agent, request).await });
    let connection = in_time(listener.accept()).await.unwrap();
    stop.stop("enough");
    let error = in_time(run).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    drop(connection);
}

/// The other agent can send a whole page as the text of an error.
#[tokio::test]
async fn a_long_error_is_cut() {
    let server = Server::start(|got| {
        let error = json!({"code": -32603, "message": "é".repeat(100_000)});
        Reply::json(&json!({"jsonrpc": "2.0", "id": got.body["id"], "error": error}))
    })
    .await;
    let agent = A2AAgent::builder().url(&server.url).build().await.unwrap();
    let error = try_whole(&agent, RunRequest::new("Hello")).await;
    let shown = error.unwrap_err().message().chars().count();
    assert!((2000..2100).contains(&shown), "{shown}");
}

/// JSON that is too deep is an error of this answer only.
#[tokio::test]
async fn deep_json_does_not_break_the_program() {
    let server = Server::start(|got| {
        let deep = "[".repeat(100_000) + &"]".repeat(100_000);
        let body = format!(
            r#"{{"jsonrpc": "2.0", "id": {}, "result": {{"message": {{"messageId": "m",
                "role": "ROLE_AGENT", "parts": [{{"data": {deep}}}]}}}}}}"#,
            got.body["id"]
        );
        Reply(200, "content-type: application/json\r\n".to_owned(), body)
    })
    .await;
    let agent = A2AAgent::builder().url(&server.url).build().await.unwrap();
    try_whole(&agent, RunRequest::new("Hello"))
        .await
        .unwrap_err();
}
