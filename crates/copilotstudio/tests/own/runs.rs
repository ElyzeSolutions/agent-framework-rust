use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_copilotstudio::{CopilotClient, CopilotStudioAgent, StreamLimits};
use agent_framework_core::types::{AgentResponse, ErrorKind};
use agent_framework_core::{
    AgentContext, AgentExt, AgentStream, Middleware, MiddlewareFuture, MiddlewareSet, Next,
    Session, StopToken,
};
use agent_framework_testkit::in_time;
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::json;

use crate::service::{Service, activity, events, started};

fn conversation(id: &str) -> Session {
    let session = Session::new();
    session.set_service_id(Some(id.into()));
    session
}

#[tokio::test]
async fn the_network_can_cut_a_stream_anywhere() {
    let text = "event: message\r\ndata: no\r\n\r\n: a comment\r\nid: 1\r\nevent: activity\r\n"
        .to_owned()
        + &format!("data: {}\r\n\r\n", activity("typing", "Grüezi ", "1"))
        + &format!(
            "event:activity\ndata:{}",
            activity("typing", "mitenand", "1")
        );
    for size in 1..text.len() {
        let parts = text.as_bytes().chunks(size);
        let parts = parts.map(|part| Ok(Bytes::copy_from_slice(part))).collect();
        let service = Service::default().then_parts(StatusCode::OK, parts);
        let session = conversation("c");
        let answer = service
            .agent()
            .run("hello")
            .session(&session)
            .stream()
            .finish()
            .await;
        assert_eq!(answer.unwrap().text(), "Grüezi mitenand", "{size}");
    }
}

#[tokio::test]
async fn a_line_has_a_limit() {
    let limits = StreamLimits {
        line: 200,
        ..StreamLimits::default()
    };
    let long = events(&[activity("message", &"x".repeat(200), "1")]);
    // The end of the line never comes. The reader must not wait for it.
    let open = "data: ".to_owned() + &"x".repeat(300);
    for text in [long, open] {
        let service = Service::default().then_text(StatusCode::OK, &text);
        let agent = service.agent_with(|client| client.with_limits(limits));
        let error = agent
            .run("hello")
            .session(&conversation("c"))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
        assert!(
            error.to_string().contains("longer than 200 bytes"),
            "{error}"
        );
        assert!(!error.to_string().contains("xx"));
    }
}

/// A service that never ends must not fill the memory, also with parts that say nothing.
#[tokio::test]
async fn an_answer_has_a_limit_for_its_size_and_its_activities() {
    let many = events(&vec![activity("typing", "word ", "1"); 6]);
    let silent = events(&vec![json!({ "type": "event" }); 6]);
    let empty = "\n".repeat(400);
    let few = StreamLimits {
        activities: 5,
        ..StreamLimits::default()
    };
    let short = StreamLimits {
        answer: 300,
        ..StreamLimits::default()
    };
    for (text, limits, expected) in [
        (&many, few, "more than 5 activities"),
        (&silent, few, "more than 5 activities"),
        (&many, short, "longer than 300 bytes"),
        (&empty, short, "longer than 300 bytes"),
    ] {
        for is_streamed in [false, true] {
            let service = Service::default().then_text(StatusCode::OK, text);
            let agent = service.agent_with(|client| client.with_limits(limits));
            let session = conversation("c");
            let run = agent.run("hello").session(&session);
            let end = if is_streamed {
                run.stream().finish().await
            } else {
                run.await
            };
            let error = end.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
            assert!(error.to_string().contains(expected), "{error}");
        }
    }
    // As many as allowed are fine.
    let service = Service::default().then_text(StatusCode::OK, &many);
    let six = StreamLimits {
        activities: 6,
        answer: many.len(),
        ..StreamLimits::default()
    };
    let agent = service.agent_with(|client| client.with_limits(six));
    let session = conversation("c");
    let stream = agent.run("hello").session(&session).stream();
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "word ".repeat(6));
}

#[tokio::test]
async fn what_came_before_a_broken_activity_arrives() {
    let text =
        events(&[activity("typing", "good", "1")]) + "event: activity\ndata: {\"text\": \"bad\n\n";
    let service = Service::default().then_text(StatusCode::OK, &text);
    let stream = service
        .agent()
        .run("hello")
        .session(&conversation("c"))
        .stream();
    let updates: Vec<_> = stream.collect().await;
    assert_eq!(updates[0].as_ref().unwrap().text(), "good");
    let error = updates[1].as_ref().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
    assert!(!format!("{error} {error:?}").contains("bad"));
}

#[tokio::test]
async fn a_refusal_has_its_kind_and_not_its_body() {
    for (status, kind) in [
        (401, ErrorKind::AgentInvalidAuth),
        (403, ErrorKind::AgentInvalidAuth),
        (404, ErrorKind::AgentInvalidRequest),
        (302, ErrorKind::Agent),
        (500, ErrorKind::Agent),
    ] {
        let status = StatusCode::from_u16(status).unwrap();
        let service = Service::default().then_text(status, "a text of the person");
        let error = service
            .agent()
            .run("hello")
            .session(&conversation("c"))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind, "{status}");
        assert_eq!(error.detail::<StatusCode>(), Some(&status));
        assert!(!format!("{error:?}").contains("person"));
    }
}

#[tokio::test]
async fn an_id_from_a_session_stays_one_part_of_the_path() {
    let service = Service::default().then(&[]);
    let session = conversation("../../admin?x=1#y");
    service
        .agent()
        .run("hello")
        .session(&session)
        .await
        .unwrap();
    let requests = service.raw_requests();
    let expected = "conversations/..%2F..%2Fadmin%3Fx%3D1%23y?api-version=2022-03-01-preview";
    assert_eq!(requests[0].path, expected);
    for id in ["", ".", ".."] {
        let service = Service::default();
        let error = service
            .agent()
            .run("hello")
            .session(&conversation(id))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert_eq!(service.requests().len(), 0);
    }
}

#[tokio::test]
async fn a_conversation_stays_when_its_first_question_fails() {
    let service = Service::default()
        .then(&[
            started("first"),
            json!({ "type": "message", "text": "Hi" }),
            started("last"),
        ])
        .then_text(StatusCode::BAD_GATEWAY, "");
    let session = Session::new();
    service
        .agent()
        .run("hello")
        .session(&session)
        .await
        .unwrap_err();
    assert_eq!(session.service_id(), Some("last".into()));
}

/// Gives the first part of an answer and then nothing more. It counts the open bodies.
#[derive(Clone, Default)]
struct Endless(Arc<AtomicUsize>);

struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Endless {
    fn agent(&self) -> CopilotStudioAgent {
        let builder = CopilotStudioAgent::builder().client(CopilotClient::new(self.clone()));
        builder.build().unwrap()
    }

    fn open(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Transport for Endless {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let open = Open(Arc::clone(&self.0));
        let parts = [
            activity("typing", "one", "1"),
            activity("typing", "two", "1"),
        ];
        let first = futures_util::stream::iter([Ok(Bytes::from(events(&parts)))]);
        let body = first
            .chain(futures_util::stream::pending())
            .map(move |part| {
                let _ = &open;
                part
            });
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::stream(body));
        Box::pin(async { Ok(answer) })
    }
}

#[tokio::test]
async fn a_stop_and_a_drop_end_the_request_and_free_the_session() {
    let service = Endless::default();
    let (agent, session) = (service.agent(), conversation("c"));

    let stop = StopToken::new();
    let mut stream = agent.run("hello").session(&session).stop(&stop).stream();
    assert_eq!(service.open(), 0, "nothing starts before the first read");
    assert_eq!(in_time(stream.next()).await.unwrap().unwrap().text(), "one");
    assert_eq!(service.open(), 1);
    stop.stop("enough");
    let error = in_time(stream.finish()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(service.open(), 0);

    let mut stream = agent.run("hello").session(&session).stream();
    in_time(stream.next()).await.unwrap().unwrap();
    // A second run of the same session would mix two answers.
    let second = agent.run("hello").session(&session).await.unwrap_err();
    assert_eq!(second.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(service.open(), 1);
    drop(stream);
    assert_eq!(service.open(), 0);
    assert!(session.begin_run().is_ok());
}

#[tokio::test]
async fn a_time_limit_of_the_transport_has_its_own_kind() {
    struct Slow;
    impl Transport for Slow {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
            let error = TransportError::new(TransportErrorKind::TimedOut, "nothing came");
            Box::pin(async { Err(error) })
        }
    }
    let agent = CopilotStudioAgent::builder()
        .client(CopilotClient::new(Slow))
        .build()
        .unwrap();
    let error = agent.run("hello").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
}

/// Runs the agent twice, or answers without it.
struct Around {
    calls: usize,
}

impl Middleware<AgentContext> for Around {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            context.reply = Some(AgentStream::from_response(AgentResponse::default()));
            for _ in 0..self.calls {
                next.run(context).await?;
                context.response().await?;
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn middleware_of_a_run_is_around_the_agent() {
    for calls in [0, 2] {
        let mut service = Service::default();
        for _ in 0..calls {
            service = service.then(&[activity("message", "answer", "1")]);
        }
        let mut middleware = MiddlewareSet::default();
        middleware.agent.push(Arc::new(Around { calls }));
        let session = conversation("c");
        let run = service.agent();
        let answer = run
            .run("hello")
            .session(&session)
            .middleware(middleware)
            .await
            .unwrap();
        assert_eq!(answer.text(), if calls == 0 { "" } else { "answer" });
        assert_eq!(service.requests().len(), calls);
    }
}

#[tokio::test]
async fn a_part_of_spaces_stays_between_two_words() {
    let service = Service::default().then(&[
        activity("typing", " ", "1"),
        activity("typing", "one", "1"),
        activity("typing", " \n", "1"),
        activity("typing", "two", "1"),
    ]);
    let stream = service
        .agent()
        .run("hello")
        .session(&conversation("c"))
        .stream();
    assert_eq!(in_time(stream.finish()).await.unwrap().text(), "one \ntwo");
}

#[tokio::test]
async fn middleware_that_has_no_place_gives_one_warning() {
    let service = Service::default().then(&[activity("message", "one", "1")]);
    let service = service.then(&[activity("message", "two", "2")]);
    agent_framework_testkit::check_left_out(&service.agent(), &conversation("c")).await;
}

/// A service can write a mark before its text that says how the letters are written.
#[tokio::test]
async fn a_stream_can_begin_with_a_mark() {
    let text = format!("\u{feff}data: {}\n\n", activity("message", "Hello", "1"));
    let text = text.replace("data: ", "event: activity\ndata: ");
    for size in [1, 2, 1000] {
        let parts = text.as_bytes().chunks(size);
        let parts = parts.map(|part| Ok(Bytes::copy_from_slice(part))).collect();
        let service = Service::default().then_parts(StatusCode::OK, parts);
        let session = conversation("c");
        let answer = service.agent().run("hello").session(&session).await;
        assert_eq!(answer.unwrap().text(), "Hello", "{size}");
    }
}
