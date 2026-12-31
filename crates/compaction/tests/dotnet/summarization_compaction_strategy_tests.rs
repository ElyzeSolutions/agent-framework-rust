use std::sync::Arc;

use agent_framework_compaction::SummarizationStrategy;
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{Entry, MessageList};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Role};

use crate::client::FakeClient;
use crate::talk::{compact, hidden, hide, reasons, texts};

fn keeping(messages: usize, client: &Arc<FakeClient>) -> SummarizationStrategy {
    SummarizationStrategy::new(Arc::clone(client) as _)
        .with_target_count(messages)
        .unwrap()
        .with_threshold(0)
}

fn talk() -> Vec<Message> {
    vec![
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
        Message::assistant("A2"),
    ]
}

/// Runs a summary that fails. The list must be the same as without it.
async fn assert_failure_changes_nothing(messages: Vec<Message>) -> MessageList {
    let mut list = MessageList::from(messages.clone());
    let strategy = keeping(1, &FakeClient::failing());
    assert!(!compact(&strategy, &mut list).await);
    let left: Vec<_> = list.visible().cloned().collect();
    assert_eq!(left.len(), messages.len());
    for (left, message) in left.iter().zip(&messages) {
        assert_eq!(
            (&left.role, &left.contents),
            (&message.role, &message.contents)
        );
    }
    list
}

fn links(entry: &Entry) -> (usize, Option<&str>) {
    let group = entry.marks.group.as_ref().unwrap();
    (
        group.summary_of_messages.len(),
        group.summarized_by.as_deref(),
    )
}

#[tokio::test]
async fn compact_async_sets_exclude_reason_async() {
    let mut list = MessageList::from(vec![Message::user("Old"), Message::user("New")]);
    compact(&keeping(1, &FakeClient::saying("Short.")), &mut list).await;
    assert_eq!(reasons(&list), [None, Some("summarized"), None]);
}

#[tokio::test]
async fn compact_async_nothing_to_summarize_returns_false_async() {
    let client = FakeClient::saying("Short.");
    let mut list = MessageList::from(vec![Message::user("Hello"), Message::assistant("Hi!")]);
    assert!(!compact(&keeping(5, &client), &mut list).await);
    // One large group is above the target, but it is the newest one.
    let calls = ["a", "b", "c"].map(|id| Content::function_call(id, "look", "{}"));
    let mut group = vec![Message::new(Role::ASSISTANT, calls.to_vec())];
    let results = ["a", "b", "c"].map(|id| Message::tool(vec![Content::function_result(id, "r")]));
    group.extend(results);
    let mut list = MessageList::from(group);
    assert!(!compact(&keeping(1, &client), &mut list).await);
    assert_eq!(hidden(&list), [0; 0]);
    assert_eq!(client.asked().len(), 0);
}

#[tokio::test]
async fn compact_async_inserts_summary_group_at_correct_position_async() {
    let mut list = MessageList::from(vec![
        Message::system("System prompt."),
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
    ]);
    compact(&keeping(1, &FakeClient::saying("Summary text.")), &mut list).await;
    assert_eq!(texts(&list), ["System prompt.", "Summary text.", "Q2"]);
    assert_eq!(links(&list.entries()[1]).0, 2);
}

#[tokio::test]
async fn compact_async_with_system_between_summarizable_groups_async() {
    let client = FakeClient::saying("Summary");
    let mut list = MessageList::from(vec![
        Message::user("Q1"),
        Message::system("System note"),
        Message::assistant("A1"),
        Message::user("Q2"),
    ]);
    assert!(compact(&keeping(1, &client), &mut list).await);
    assert_eq!(texts(&list), ["Summary", "System note", "Q2"]);
    assert!(!client.asked()[0][1].text().contains("System note"));
}

#[tokio::test]
async fn compact_async_with_pre_excluded_group_async() {
    let client = FakeClient::saying("Summary");
    let mut list = MessageList::from(talk());
    hide(&mut list, 0);
    assert!(compact(&keeping(1, &client), &mut list).await);
    assert_eq!(texts(&list), ["Summary", "A2"]);
    let first = list.entries().iter();
    let first = first
        .clone()
        .find(|entry| entry.message.text() == "Q1")
        .unwrap();
    assert_eq!(
        first.marks.exclude_reason.as_deref(),
        Some("Test exclusion")
    );
    let asked = client.asked()[0][1].text();
    assert!(!asked.contains("Q1") && asked.contains("A1") && asked.contains("Q2"));
}

#[tokio::test]
async fn compact_async_uses_custom_prompt_async() {
    let client = FakeClient::saying("Custom summary.");
    let prompt = "Summarize in bullet points only.";
    let mut list = MessageList::from(vec![Message::user("Q1"), Message::user("Q2")]);
    let strategy = keeping(1, &client).with_prompt(prompt);
    compact(&strategy, &mut list).await;
    let asked = &client.asked()[0];
    assert_eq!(asked.len(), 2);
    assert_eq!(
        (&asked[0].role, asked[0].text().as_str()),
        (&Role::SYSTEM, prompt)
    );
    assert_eq!(asked[1].role, Role::USER);
    assert!(asked[1].text().contains("Q1") && !asked[1].text().contains("Q2"));
}

#[tokio::test]
async fn compact_async_llm_failure_restores_groups_async() {
    let messages = talk()[..3].to_vec();
    let list = assert_failure_changes_nothing(messages).await;
    assert_eq!(hidden(&list), [0; 0]);
    assert_eq!(reasons(&list), [None; 3]);
}

#[tokio::test]
async fn compact_async_llm_failure_does_not_insert_summary_group_async() {
    let messages = vec![Message::user("Q1"), Message::user("Q2")];
    let list = assert_failure_changes_nothing(messages).await;
    assert_eq!(list.len(), 2);
    assert!(list.entries().iter().all(|entry| links(entry) == (0, None)));
}

#[tokio::test]
async fn compact_async_llm_failure_preserves_all_original_messages_async() {
    let list = assert_failure_changes_nothing(talk()).await;
    assert_eq!(texts(&list), ["Q1", "A1", "Q2", "A2"]);
}

#[tokio::test]
async fn compact_async_llm_failure_with_multiple_excluded_groups_restores_all_async() {
    let mut messages = vec![Message::system("System prompt")];
    messages.extend(talk());
    messages.push(Message::user("Q3"));
    let list = assert_failure_changes_nothing(messages).await;
    assert_eq!(list.visible().count(), 6);
    assert_eq!(reasons(&list), [None; 6]);
    assert!(list.entries().iter().all(|entry| links(entry) == (0, None)));
}

#[tokio::test]
async fn compact_async_cancellation_propagates_async() {
    let client = FakeClient::new(vec![Err(Error::new(ErrorKind::Cancelled, "Cancelled"))]);
    let mut list = MessageList::from(vec![Message::user("Q1"), Message::user("Q2")]);
    let error = keeping(1, &client).compact(&mut list).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(texts(&list), ["Q1", "Q2"]);
    assert_eq!(list.len(), 2);
}
