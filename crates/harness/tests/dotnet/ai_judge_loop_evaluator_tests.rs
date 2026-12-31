//! `AIJudgeLoopEvaluatorTests.cs`

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_harness::looping::Judge;
use agent_framework_testkit::{FakeClient, say};

use super::{decide, next_text};

#[tokio::test]
async fn evaluate_async_custom_feedback_message_template_is_honored_async() {
    let verdict = r#"{"answered": false, "reasoning": "add unit tests"}"#;
    let judge = Judge::new(FakeClient::new([say(verdict)])).with_text("Please address: {feedback}");
    let decision = decide(&judge, "go".into(), "partial answer").await;
    let expected = "Please address: add unit tests";
    assert_eq!(next_text(&decision).as_deref(), Some(expected));
    assert_eq!(decision.feedback(), Some("add unit tests"));
}

#[tokio::test]
async fn evaluate_async_non_text_request_content_is_forwarded_to_judge_async() {
    let client = FakeClient::new([say(r#"{"answered": true}"#)]);
    let judge = Judge::new(client.clone());
    let image = Content::data([1, 2, 3, 4], "image/png");
    let request = Message::new(Role::USER, vec![image.clone()]);
    decide(&judge, request, "partial answer").await;
    let requests = client.requests();
    let entries = requests[0].messages.entries().iter();
    let mut contents = entries.flat_map(|entry| &entry.message.contents);
    assert!(contents.any(|content| *content == image));
}
