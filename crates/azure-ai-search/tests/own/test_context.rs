//! What the Python tests of the context providers do not cover.

use agent_framework_azure_ai_search::{AzureSearchContext, SearchConnection};
use agent_framework_types::{ErrorKind, Message};
use agent_framework_vectors::testing::{Answer, FakeService};
use serde_json::json;

use crate::support::context::{
    AGENTIC, agentic, connection, documents, from_index, knowledge_service, run_with, semantic,
};
use crate::support::{Person, log, rows};

fn question() -> Vec<Message> {
    vec![Message::user("question")]
}

/// A provider without the person would show the model documents that the person may not see.
#[tokio::test]
async fn an_index_is_searched_in_the_name_of_the_person() {
    let service = documents(Vec::new());
    let person = Person::new("user-token");
    let connection = connection(&service, AGENTIC).for_person(person.clone());
    let provider = AzureSearchContext::builder(connection).index_name("test-index");
    run_with(&provider.build().unwrap(), question())
        .await
        .unwrap();
    let search = service.find("POST", "/docs/search.post.search");
    assert_eq!(
        search[0].header("x-ms-query-source-authorization"),
        "user-token"
    );
    assert_eq!(person.asked(), 1);
}

/// Another process makes the source between the question if it is there and the request that makes it.
#[tokio::test]
async fn a_source_that_another_program_makes_is_no_error() {
    let service = FakeService::new(|seen| match seen.line().as_str() {
        "GET knowledgesources('test-index-source')" => Answer::Json(404, json!({})),
        "POST knowledgesources" => Answer::Json(409, json!({})),
        _ => Answer::Json(200, json!({})),
    });
    let provider = from_index(SearchConnection::over(service.clone()));
    let found = run_with(&provider.build().unwrap(), question()).await;
    assert_eq!(found.unwrap().len(), 2);
}

/// After an error, or after a run that a caller stopped, the next run makes the knowledge base ready.
#[tokio::test]
async fn a_failed_start_is_tried_again() {
    let mut count = 0;
    let service = FakeService::new(move |seen| {
        count += 1;
        match count {
            1 => Answer::Json(500, json!({ "error": { "message": "text of a person" } })),
            2 => Answer::Silence,
            _ if seen.method == "GET" => Answer::Json(200, json!({ "knowledgeSources": [] })),
            _ => Answer::Json(200, json!({})),
        }
    });
    let provider = agentic(&service).build().unwrap();
    let error = run_with(&provider, question()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(!log(&error).contains("text of a person"));
    let limit = std::time::Duration::from_millis(50);
    let stopped = tokio::time::timeout(limit, run_with(&provider, question())).await;
    assert!(stopped.is_err());
    assert_eq!(run_with(&provider, question()).await.unwrap().len(), 2);
}

/// A name in an answer of the service goes into the path of the next request.
#[tokio::test]
async fn a_hostile_name_of_a_source_is_an_error() {
    let service = knowledge_service(&[("a')/../x", "web")], json!({}));
    let provider = agentic(&service).build().unwrap();
    let error = run_with(&provider, question()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn a_wrong_answer_is_an_error() {
    for wrong in [
        json!({ "response": 1 }),
        json!({ "references": [1] }),
        json!([1]),
    ] {
        let service = knowledge_service(&[], wrong);
        let provider = agentic(&service).build().unwrap();
        let error = run_with(&provider, question()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[tokio::test]
async fn a_failed_search_ends_the_run() {
    let service = FakeService::new(|seen| match seen.method.as_str() {
        "GET" => Answer::Json(200, json!({ "fields": [] })),
        _ => Answer::Json(400, json!({ "error": { "message": "no" } })),
    });
    let provider = semantic(&service).build().unwrap();
    let error = run_with(&provider, question()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
}

#[test]
fn numbers_and_names_are_checked() {
    let service = FakeService::unused();
    let errors = [
        semantic(&service).top(0).build().map(drop).unwrap_err(),
        semantic(&service)
            .index_name("a/b")
            .build()
            .map(drop)
            .unwrap_err(),
        agentic(&service).history(0).build().map(drop).unwrap_err(),
        agentic(&service)
            .knowledge_base_name("a'b")
            .build()
            .map(drop)
            .unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    // The source gets a longer name than the index.
    let connection = SearchConnection::over(service);
    let long = from_index(connection).index_name("a".repeat(125)).build();
    assert_eq!(long.map(drop).unwrap_err().kind(), ErrorKind::InvalidValue);
}

/// Another provider can see that these messages are not new knowledge.
#[tokio::test]
async fn messages_have_the_mark_of_the_provider() {
    let service = FakeService::new(|_| rows(&[json!({ "content": "text" })]));
    let provider = semantic(&service).id("hotels").build().unwrap();
    let found = run_with(&provider, question()).await.unwrap();
    for message in &found {
        let mark = &message.additional_properties["_attribution"];
        assert_eq!(mark["source_id"], "hotels");
    }
}
