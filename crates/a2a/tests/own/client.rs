//! The agent that calls another one.

use std::sync::Arc;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2AAgent, A2ASession, RequestMetadata};
use agent_framework_core::types::{AgentResponse, Content, ErrorKind, Result};
use agent_framework_core::{
    Agent as _, AgentContext, AgentExt as _, AgentStream, BoxFuture, ContextProvider, RunRequest,
    Session, StopToken, ToolCall, Turn, Values, from_fn,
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

/// Errors go into logs, and the address of an agent can have a key.
#[tokio::test]
async fn an_error_shows_no_key_of_an_address() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let place = listener.local_addr().unwrap();
    // It closes each connection without an answer.
    tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let url = format!("http://name:SECRET@{place}/agent?code=SECRET");
    for binding in ["JSONRPC", "HTTP+JSON"] {
        let builder = A2AAgent::builder().url(&url).bindings([binding]);
        let agent = builder.build().await.unwrap();
        let error = try_whole(&agent, RunRequest::new("Hello"))
            .await
            .unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(shown.contains(&place.to_string()), "{shown}");
        assert!(error.downcast_ref::<A2AError>().is_some());
    }
    let found = A2AAgent::builder().discover(&url).build().await;
    let shown = format!("{:?}", found.unwrap_err());
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn debug_of_the_metadata_shows_only_names() {
    let metadata = json!({"token": "SECRET"});
    let metadata = RequestMetadata(serde_json::from_value(metadata).unwrap());
    let shown = format!("{metadata:?}");
    assert!(
        shown.contains("token") && !shown.contains("SECRET"),
        "{shown}"
    );
}

/// The agent refused the stream, so the message goes again, and only one time.
#[tokio::test]
async fn an_agent_that_does_not_stream_gets_the_message_again() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.refuse_streams();
    remote.add(says("m", "Whole"));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!((updates.len(), answer.text()), (1, "Whole".to_owned()));
    assert_eq!(remote.calls(), ["stream", "send"]);
}

/// Two runs of one agent at the same time have nothing to do with each other.
#[tokio::test]
async fn two_runs_at_once_keep_their_sessions_apart() {
    let server = Server::start(|got| {
        let said = &got.body["params"]["message"]["parts"][0]["text"];
        let said = said.as_str().unwrap();
        let message = json!({
            "messageId": said, "contextId": format!("context of {said}"), "role": "ROLE_AGENT",
            "parts": [{"text": format!("answer to {said}")}],
        });
        Reply::json(
            &json!({"jsonrpc": "2.0", "id": got.body["id"], "result": {"message": message}}),
        )
    })
    .await;
    let agent = A2AAgent::builder().url(&server.url).build().await.unwrap();
    let (one, two) = (Session::new(), Session::new());
    let (first, second) = tokio::join!(
        whole(&agent, within(&one, "one")),
        whole(&agent, within(&two, "two"))
    );
    for (name, session, answer) in [("one", one, first), ("two", two, second)] {
        assert_eq!(answer.text(), format!("answer to {name}"));
        let context = A2ASession::of(&session).context_id;
        assert_eq!(context, Some(format!("context of {name}")));
    }
}

/// The same two headers as in the requests to a model.
#[tokio::test]
async fn a_request_names_the_framework() {
    let server = Server::start(|got| {
        let message = json!({"messageId": "m", "role": "ROLE_AGENT", "parts": [{"text": "Hello"}]});
        let result = json!({"message": message});
        Reply::json(&json!({"jsonrpc": "2.0", "id": got.body["id"], "result": result}))
    })
    .await;
    let agent = A2AAgent::builder().name("a").url(&server.url);
    let agent = agent.build().await.unwrap();
    whole(&agent, RunRequest::new("Hi")).await;
    let version = env!("CARGO_PKG_VERSION");
    let head = &server.got()[0].head;
    for line in [
        format!("\r\nuser-agent: agent-framework-rust/{version}\r\n"),
        format!("\r\nagent-framework-version: rust/{version}\r\n"),
    ] {
        assert!(head.contains(&line), "{head}");
    }
}

/// A provider with a rule for tools, for example one with security labels.
struct Rule;

impl ContextProvider for Rule {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool_middleware(from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move { next.run(call).await })
        }));
        Box::pin(async { Ok(()) })
    }
}

/// The tools run on the other side, where nothing asks the rule. So nothing is sent.
#[tokio::test]
async fn a_provider_with_middleware_is_an_error() {
    let remote = Remote::default();
    let agent = remote.builder().context_provider(Rule);
    let agent = agent.build().await.unwrap();
    let error = agent.run("Hello").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert_eq!(remote.calls().len(), 0);
}

#[tokio::test]
async fn the_reason_of_a_failure_stays_beside_a_part_of_the_result() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let mut failed = task("job", "ctx", TaskState::Failed);
    let reason = says("reason", "quota exceeded");
    failed.status.message = Some(reason.clone());
    failed.history = Some(vec![reason]);
    failed.artifacts = Some(vec![artifact("a", vec![Part::text("partial")])]);
    remote.add(failed);
    let answer = in_time(whole(&agent, RunRequest::new("go"))).await;
    assert!(answer.text().contains("partial"));
    assert_eq!(answer.text().matches("quota exceeded").count(), 1);
}

#[tokio::test]
async fn the_end_of_an_older_run_does_not_hide_a_new_question() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    remote.add(chunk("old", "a", Part::text("first"), false));
    remote.add(changed("old", TaskState::Completed, None));
    let mut first = agent.respond(within(&session, "first"));
    in_time(first.next()).await.unwrap().unwrap();

    let mut new = task("new", "ctx", TaskState::InputRequired);
    new.status.message = Some(says("q", "Which date?"));
    remote.add(new);
    let second = in_time(try_whole(&agent, within(&session, "second"))).await;
    if let Ok(answer) = second {
        assert_eq!(answer.user_input_requests().count(), 1);
        assert_eq!(A2ASession::of(&session).task_id.as_deref(), Some("new"));
        in_time(first.finish()).await.unwrap();
        assert_eq!(A2ASession::of(&session).task_id.as_deref(), Some("new"));
    } else {
        assert_eq!(
            remote.calls().len(),
            1,
            "reject a busy session before sending"
        );
    }
}

/// Each way in which the reason can come gives it one time, also when the messages have no id.
#[tokio::test]
async fn the_reason_of_a_failure_comes_one_time() {
    for id in ["reason", ""] {
        for (has_artifact, has_history) in
            [(true, true), (true, false), (false, true), (false, false)]
        {
            for with_status in [true, false] {
                let remote = Remote::default();
                let agent = remote.agent().await;
                let reason = says(id, "quota exceeded");
                let mut failed = task("job", "ctx", TaskState::Failed);
                failed.status.message = Some(reason.clone());
                failed.history = has_history.then(|| vec![reason.clone()]);
                failed.artifacts =
                    has_artifact.then(|| vec![artifact("a", vec![Part::text("partial")])]);
                if with_status {
                    remote.add(changed("job", TaskState::Failed, Some(reason)));
                }
                remote.add(failed);
                let (_, answer) = in_time(streamed(&agent, RunRequest::new("go"))).await;
                let text = answer.text();
                let case = format!("{id:?} {has_artifact} {has_history} {with_status}: {text}");
                assert_eq!(text.matches("quota exceeded").count(), 1, "{case}");
                assert_eq!(text.contains("partial"), has_artifact, "{case}");
            }
        }
    }
}

/// A run that ended, failed or was left gives the session free.
#[tokio::test]
async fn a_session_has_one_run_at_a_time() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let session = Session::new();
    remote.add(chunk("old", "a", Part::text("first"), false));
    let mut first = agent.respond(within(&session, "first"));
    in_time(first.next()).await.unwrap().unwrap();
    let error = try_whole(&agent, within(&session, "second")).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(remote.calls().len(), 1);
    drop(first);
    let nothing = RunRequest {
        input: Vec::new(),
        ..within(&session, "")
    };
    try_whole(&agent, nothing).await.unwrap_err();
    remote.add(task("new", "ctx", TaskState::Completed));
    whole(&agent, within(&session, "third")).await;
    assert!(session.begin_run().is_ok());
}

#[tokio::test]
async fn middleware_that_has_no_place_gives_one_warning() {
    let remote = Remote::default();
    remote.answer(vec![says("m-1", "One").into()]);
    remote.answer(vec![says("m-2", "Two").into()]);
    agent_framework_testkit::check_left_out(&remote.agent().await, &Session::new()).await;
}
