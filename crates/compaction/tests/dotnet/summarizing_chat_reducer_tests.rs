use std::sync::Arc;

use agent_framework_compaction::SummarizationStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, ErrorKind, Message, Role};

use crate::client::FakeClient;
use crate::talk::{compact, result, texts};

fn reducer(client: &Arc<FakeClient>, target: usize, threshold: usize) -> SummarizationStrategy {
    SummarizationStrategy::new(Arc::clone(client) as _)
        .with_target_count(target)
        .unwrap()
        .with_threshold(threshold)
}

fn starts(text: &str, start: &str) {
    assert!(
        text.starts_with(start),
        "{text:?} does not start with {start:?}"
    );
}

#[test]
fn constructor_throws_on_invalid_target_count() {
    // The type of the number allows no negative one.
    let strategy = SummarizationStrategy::new(FakeClient::saying("Summary"));
    let error = strategy.with_target_count(0).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn reduce_async_respects_target_and_threshold_counts() {
    for (target, threshold, count, summarizes) in [
        (5, 0, 5, false),
        (5, 0, 4, false),
        (5, 0, 6, true),
        (5, 2, 7, false),
        (5, 2, 8, true),
    ] {
        let client = FakeClient::saying("Summary");
        let all: Vec<_> = (0..count)
            .map(|number| format!("Message {number}"))
            .collect();
        let messages: Vec<_> = all
            .iter()
            .map(|text| Message::assistant(text.as_str()))
            .collect();
        let mut list = MessageList::from(messages);
        let changed = compact(&reducer(&client, target, threshold), &mut list).await;
        assert_eq!(changed, summarizes);
        assert_eq!(client.asked().len(), usize::from(summarizes));
        let mut expected = all.clone();
        if summarizes {
            expected.splice(..count - target, ["Summary".to_owned()]);
        }
        assert_eq!(texts(&list), expected);
    }
}

#[tokio::test]
async fn reduce_async_preserves_complete_tool_call_sequence() {
    let client = FakeClient::saying("Asked about time");
    let other = Content::function_call("call2", "send_mail", "{}");
    let request = Content::approval_request("uir1", other);
    let answer = request.to_approval_response(true).unwrap();
    let call = Content::function_call("call1", "get_weather", "{}");
    let mut list = MessageList::from(vec![
        Message::user("What's the time?"),
        Message::assistant("Let me check"),
        Message::user("What's the weather?"),
        Message::new(Role::ASSISTANT, vec![call, request]),
        result("call1", "Sunny"),
        Message::new(Role::USER, vec![answer]),
        Message::assistant("It's sunny"),
    ]);
    // The newest two messages would cut the call from its result and its request from the answer.
    assert!(compact(&reducer(&client, 2, 0), &mut list).await);
    let asked = client.asked()[0][1].text();
    assert!(!asked.contains("get_weather") && !asked.contains("Sunny"));
    let left: Vec<_> = list.visible().cloned().collect();
    assert_eq!(left.len(), 5);
    assert_eq!(left[0].text(), "Asked about time");
    assert!(left[1].contents[0].as_function_call().is_some());
    assert!(left[1].contents[1].as_approval_request().is_some());
    assert!(left[2].contents[0].as_function_result().is_some());
    assert!(left[3].contents[0].as_approval_response().is_some());
    assert_eq!(left[4].text(), "It's sunny");
}

#[tokio::test]
async fn can_have_summarized_conversation() {
    let first = "The user asked for information about golden retrievers.";
    let second = "The user and assistant are discussing characteristics of golden retrievers.";
    let client = FakeClient::new(vec![Ok(first.to_owned()), Ok(second.to_owned())]);
    let strategy = reducer(&client, 2, 0);
    let mut list = MessageList::from(vec![
        Message::user("Hi there! Can you tell me about golden retrievers?"),
        Message::assistant("Of course! Golden retrievers are known for their friendly attitudes."),
        Message::user("What kind of exercise do they need?"),
        Message::assistant("Golden retrievers are quite active and need regular exercise."),
        Message::user("Are they good with kids?"),
    ]);
    assert!(compact(&strategy, &mut list).await);
    let asked = client.asked()[0][1].text();
    for part in ["Hi there!", "Of course!", "What kind of exercise"] {
        assert!(asked.contains(part));
    }
    assert!(!asked.contains("quite active"));
    let left = texts(&list);
    assert_eq!(left.len(), 3);
    starts(&left[0], first);
    starts(&left[1], "Golden retrievers are quite");
    starts(&left[2], "Are they good with kids");

    list.push(Message::assistant(
        "Golden retrievers get along well with kids!",
    ));
    list.push(Message::user("Do they make good lap dogs?"));
    assert!(compact(&strategy, &mut list).await);
    let asked = client.asked()[1][1].text();
    for part in [
        first,
        "Golden retrievers are quite",
        "Are they good with kids",
    ] {
        assert!(asked.contains(part));
    }
    assert!(!asked.contains("Hi there!"));
    let left = texts(&list);
    assert_eq!(left.len(), 3);
    starts(&left[0], second);
    starts(&left[1], "Golden retrievers get along");
    starts(&left[2], "Do they make good lap dogs");
}
