//! What happens after the first message of a person.

use agent_framework_core::types::Message;
use agent_framework_purview::PurviewFailure;
use agent_framework_testkit::HttpReply;
use http::StatusCode;
use serde_json::json;

use crate::support::{
    ACTIVITIES, APPLICATION, Answers, Graph, PROCESS, SCOPES, USER, person, scope, settings,
    status, upload, warm,
};

#[tokio::test]
async fn background_job_runner_scope_retrieval_no_applicable_scopes_caches_and_queues_content_activity_async()
 {
    let graph = Graph::with_scopes(&json!([]));
    let processor = graph.processor(&person(USER), settings());
    warm(&processor).await;
    assert_eq!((graph.count(SCOPES), graph.count(ACTIVITIES)), (1, 1));
    warm(&processor).await;
    assert_eq!((graph.count(SCOPES), graph.count(ACTIVITIES)), (1, 2));
}

#[tokio::test]
async fn background_job_runner_scope_retrieval_applicable_scope_caches_without_content_activity_async()
 {
    let scope = scope(APPLICATION, "app-id", "evaluateInline", &json!([]));
    let graph = Graph::with_scopes(&json!([scope]));
    let processor = graph.processor(&person(USER), settings());
    warm(&processor).await;
    warm(&processor).await;
    assert_eq!((graph.count(SCOPES), graph.count(ACTIVITIES)), (1, 0));
}

#[tokio::test]
async fn background_job_runner_scope_retrieval_payment_required_caches_for_subsequent_calls_async()
{
    let graph = Graph::new(Answers {
        scopes: status(StatusCode::PAYMENT_REQUIRED),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    warm(&processor).await;
    let sent = graph.0.sent().len();
    let error = upload(&processor, &[Message::user("x")]).await.unwrap_err();
    let failure = PurviewFailure::of(&error);
    assert_eq!(failure, Some(PurviewFailure::PaymentRequired));
    assert_eq!(graph.0.sent().len(), sent, "nothing goes to the service");
}

#[tokio::test]
async fn process_messages_async_cache_miss_when_scope_retrieval_cannot_queue_calls_process_content_inline_async()
 {
    let block = json!({"policyActions": [{"action": "blockAccess"}]});
    let graph = Graph::new(Answers {
        process: HttpReply::json(&block),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    processor.shut_down().await;
    let verdict = upload(&processor, &[Message::user("x")]).await.unwrap();
    assert!(verdict.is_blocked);
    assert_eq!((graph.count(PROCESS), graph.count(SCOPES)), (1, 0));
    assert_eq!(
        graph.requests(PROCESS)[0].headers["prefer"],
        "evaluateInline"
    );
}

/// A message sees the scopes of the cache once. Then the service says that they changed, and the program reads them again.
#[tokio::test]
async fn process_messages_async_invalidates_cache_when_protection_scope_modified_async() {
    let scope = scope(APPLICATION, "app-id", "evaluateInline", &json!([]));
    let graph = Graph::new(Answers {
        process: HttpReply::json(&json!({"protectionScopeState": "modified"})),
        scopes: HttpReply::json(&json!({"scopeIdentifier": "scope-123", "value": [scope]})),
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), settings());
    for _ in 0..3 {
        warm(&processor).await;
    }
    let requests = graph.requests(PROCESS);
    let known = requests.iter().map(|it| it.headers.get("if-none-match"));
    let known: Vec<_> = known.map(|it| it.map(|it| it.to_str().unwrap())).collect();
    assert_eq!(known, [None, Some("scope-123"), None]);
    assert_eq!(graph.count(SCOPES), 2);
}
