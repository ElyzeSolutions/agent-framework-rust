//! When a part of the check does not work, no text gets through without an answer of the service.

use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_purview::{PurviewCache, PurviewFailure};
use agent_framework_testkit::{HttpReply, Logs};
use http::StatusCode;
use serde_json::{Value, json};

use crate::support::{
    Answers, Graph, PROCESS, SCOPES, USER, person, settings, status, upload, warm,
};

const SECRET: &str = "ssn 120-98-1437";

fn not_json() -> HttpReply {
    HttpReply::status(StatusCode::OK, format!("not json: {SECRET}"))
}

#[tokio::test]
async fn an_answer_that_nobody_can_read_is_no_permission() {
    for body in ["not json", "", "null", "[]", r#"{"policyActions": 1}"#] {
        let graph = Graph::new(Answers {
            process: HttpReply::status(StatusCode::OK, body),
            ..Answers::default()
        });
        let processor = graph.processor(&person(USER), settings());
        let error = upload(&processor, &[Message::user("x")]).await.unwrap_err();
        let failure = PurviewFailure::of(&error);
        assert_eq!(failure, Some(PurviewFailure::Service), "{body}");
    }
}

/// Else a broken answer would say for hours that no policy is for the person.
#[tokio::test]
async fn scopes_that_nobody_can_read_are_not_kept() {
    let graph = Graph::new(Answers {
        scopes: not_json(),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    warm(&processor).await;
    warm(&processor).await;
    assert_eq!((graph.count(PROCESS), graph.count(SCOPES)), (2, 2));
}

struct BrokenCache;

fn broken<T: Send + 'static>() -> BoxFuture<'static, Result<T>> {
    let error = Error::new(ErrorKind::Other, "the cache is away");
    Box::pin(std::future::ready(Err(error)))
}

impl PurviewCache for BrokenCache {
    fn get<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<Value>>> {
        broken()
    }

    fn set<'a>(&'a self, _: &'a str, _: Value, _: Duration) -> BoxFuture<'a, Result<()>> {
        broken()
    }

    fn remove<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
        broken()
    }
}

#[tokio::test]
async fn without_the_cache_the_service_decides_each_time() {
    let block = json!({"policyActions": [{"action": "blockAccess"}]});
    let graph = Graph::new(Answers {
        process: HttpReply::json(&block),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    let processor = processor.with_cache(BrokenCache);
    for _ in 0..2 {
        let verdict = upload(&processor, &[Message::user("x")]).await.unwrap();
        assert!(verdict.is_blocked);
        processor.finish().await;
    }
}

#[tokio::test]
async fn no_text_of_a_person_gets_into_a_log_or_an_error() {
    let repeats = |code| HttpReply::status(code, SECRET);
    for process in [
        not_json(),
        HttpReply::json(&json!({"policyActions": SECRET})),
        repeats(StatusCode::BAD_REQUEST),
        repeats(StatusCode::UNAUTHORIZED),
        HttpReply::json(&json!({})),
    ] {
        let logs = Logs::start();
        let graph = Graph::new(Answers {
            process,
            scopes: not_json(),
            activities: repeats(StatusCode::INTERNAL_SERVER_ERROR),
        });
        let processor = graph.processor(&person(USER), settings());
        let result = upload(&processor, &[Message::user(SECRET)]).await;
        processor.finish().await;
        let shown = format!("{result:?} {:?} {:?}", logs.lines(), logs.spans());
        assert!(!shown.contains(SECRET), "{shown}");
        assert!(!shown.contains("header."), "no token: {shown}");
    }
}

#[tokio::test]
async fn two_first_messages_at_the_same_time_both_wait_for_the_service() {
    let graph = Graph::new(Answers {
        process: status(StatusCode::FORBIDDEN),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    let (one, two) = ([Message::user("a")], [Message::user("b")]);
    let (one, two) = tokio::join!(upload(&processor, &one), upload(&processor, &two));
    assert!(one.is_err() && two.is_err());
    assert_eq!(graph.count(PROCESS), 2);
}
