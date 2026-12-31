//! Which messages make the question.

use agent_framework_types::Message;

use crate::support::context::{documents, run_with, search_body, semantic};

/// The words of the search for these messages.
async fn searched(input: Vec<Message>) -> String {
    let service = documents(Vec::new());
    let provider = semantic(&service).build().unwrap();
    run_with(&provider, input).await.unwrap();
    search_body(&service)["search"].as_str().unwrap().to_owned()
}

async fn searches_nothing(input: Vec<Message>) {
    let service = documents(Vec::new());
    let provider = semantic(&service).build().unwrap();
    run_with(&provider, input).await.unwrap();
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_filters_non_user_assistant() {
    let input = vec![
        Message::system("system prompt"),
        Message::user("actual question"),
    ];
    assert_eq!(searched(input).await, "actual question");
}

#[tokio::test]
async fn test_only_system_messages_no_search() {
    searches_nothing(vec![Message::system("system prompt")]).await;
}

#[tokio::test]
async fn test_whitespace_only_messages_filtered() {
    searches_nothing(vec![Message::user("   ")]).await;
}

#[tokio::test]
async fn test_assistant_messages_included() {
    let input = vec![
        Message::user("first question"),
        Message::assistant("first answer"),
        Message::user("follow up"),
    ];
    assert_eq!(
        searched(input).await,
        "first question\nfirst answer\nfollow up"
    );
}
