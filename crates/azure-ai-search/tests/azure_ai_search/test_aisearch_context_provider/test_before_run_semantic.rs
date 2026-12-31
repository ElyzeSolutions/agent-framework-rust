//! What a run gets from an index.

use agent_framework_types::Message;
use serde_json::json;

use crate::support::context::{PROMPT, documents, run_with, search_body, semantic};

#[tokio::test]
async fn test_results_added_to_context() {
    let service = documents(vec![json!({ "id": "doc1", "content": "test document" })]);
    let provider = semantic(&service).build().unwrap();
    let input = vec![Message::user("test query")];
    let found = run_with(&provider, input).await.unwrap();
    search_body(&service);
    let texts: Vec<_> = found.iter().map(Message::text).collect();
    assert_eq!(texts, [PROMPT, "[Source: doc1] test document"]);
}

#[tokio::test]
async fn test_empty_input_no_search() {
    let service = documents(vec![json!({ "content": "text" })]);
    let provider = semantic(&service).build().unwrap();
    assert_eq!(run_with(&provider, Vec::new()).await.unwrap().len(), 0);
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_no_results_no_messages() {
    let service = documents(Vec::new());
    let provider = semantic(&service).build().unwrap();
    let input = vec![Message::user("test query")];
    assert_eq!(run_with(&provider, input).await.unwrap().len(), 0);
    search_body(&service);
}

#[tokio::test]
async fn test_context_prompt_prepended() {
    let service = documents(vec![json!({ "content": "text" })]);
    let provider = semantic(&service).prompt("Custom search context:");
    let input = vec![Message::user("test query")];
    let found = run_with(&provider.build().unwrap(), input).await.unwrap();
    assert_eq!(found[0].text(), "Custom search context:");
}
