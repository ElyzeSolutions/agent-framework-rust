//! What a summary covers, and what its model reads.

use std::sync::Arc;

use agent_framework_compaction::{
    SummarizationStrategy, ToolResultCompactionStrategy, message_line, select_summary_input,
};
use agent_framework_core::transcript::{CharacterEstimate, MessageList};
use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::client::FakeClient;
use crate::talk::{answer, calls, hidden, model_call, run_of, texts, with};

fn two_answers() -> SummarizationStrategy {
    let client = FakeClient::new(vec![
        Ok("first summary".to_owned()),
        Ok("second summary".to_owned()),
    ]);
    SummarizationStrategy::new(client)
        .with_target_count(1)
        .unwrap()
        .with_threshold(0)
}

#[tokio::test]
async fn a_second_summary_covers_the_first_one() {
    let compaction = with(two_answers());
    let mut run = run_of(vec![
        Message::user("a"),
        Message::assistant("b"),
        Message::user("c"),
    ]);
    assert_eq!(
        texts(&model_call(&mut run, &compaction).await),
        ["first summary", "c"]
    );
    run.push(
        Message::assistant("d"),
        agent_framework_core::transcript::Origin::Run,
    );
    assert_eq!(
        texts(&model_call(&mut run, &compaction).await),
        ["second summary", "d"]
    );

    let entries = run.entries();
    assert_eq!(entries.len(), 6);
    assert_eq!(hidden(entries).len(), 4);
    let first = entries
        .iter()
        .find(|entry| entry.message.text() == "first summary")
        .unwrap();
    let second = entries
        .iter()
        .find(|entry| entry.message.text() == "second summary")
        .unwrap();
    let by = first.marks.group.as_ref().unwrap().summarized_by.as_ref();
    assert_eq!(by, second.message.message_id.as_ref());
}

#[tokio::test]
async fn a_new_summary_never_has_the_id_of_an_old_one() {
    // A stored history has the summary of an earlier run and the same length as the list then.
    let old = Message {
        message_id: Some("summary_3".to_owned()),
        ..Message::assistant("old summary")
    };
    let mut run = run_of(vec![old, Message::user("a"), Message::user("b")]);
    let list = model_call(&mut run, &with(two_answers())).await;
    assert_eq!(texts(&list), ["first summary", "b"]);
    let mut ids: Vec<_> = run
        .entries()
        .iter()
        .map(|entry| entry.message.message_id.clone().unwrap())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 4);
}

#[test]
fn an_empty_prompt_is_the_default_one() {
    let client = FakeClient::saying("s");
    let strategy = SummarizationStrategy::new(Arc::clone(&client) as _).with_prompt("");
    let strategy = strategy.with_target_count(1).unwrap().with_threshold(0);
    let mut list = MessageList::from(vec![Message::user("a"), Message::user("b")]);
    let (changed, _) = crate::logs::logs_of(agent_framework_core::CompactionStrategy::compact(
        &strategy, &mut list,
    ));
    assert!(changed.unwrap());
    let request = client.asked().remove(0);
    assert_eq!(
        request[0].text(),
        agent_framework_compaction::DEFAULT_SUMMARIZATION_PROMPT
    );
    assert_eq!(request[1].text(), "1. [user] a");
}

#[test]
fn the_model_of_the_summary_reads_no_reasoning_and_no_secret_error() {
    let mut failed = Content::function_result("c", "It did not work.");
    failed.as_function_result_mut().unwrap().exception = Some("password=1234".to_owned());
    let thought = Message::new(
        Role::ASSISTANT,
        vec![
            Content::reasoning("my secret thought"),
            Content::text("Hello"),
        ],
    );
    let only_thought = Message::new(
        Role::ASSISTANT,
        vec![Content::reasoning("my secret thought")],
    );
    let messages = [thought, only_thought, Message::tool(vec![failed])];
    let groups: Vec<Vec<&Message>> = vec![messages.iter().collect()];
    let input = select_summary_input(&groups, "prompt", None, &CharacterEstimate);
    assert_eq!(
        input.text,
        "1. [assistant] Hello\n2. [assistant] text_reasoning\n3. [tool] function_result: error: It did not work. [call_id=c]"
    );
}

#[test]
fn a_result_that_is_a_list_is_json_for_the_model() {
    let mut result = Content::function_result("c", "");
    let content = result.as_function_result_mut().unwrap();
    (content.items, content.result) = (None, Some(json!([{"name": "Zoë"}, 2])));
    let line = message_line(1, &Message::tool(vec![result.clone()]));
    assert_eq!(
        line,
        r#"1. [tool] function_result: [{"name": "Zoë"}, 2] [call_id=c]"#
    );
    result.as_function_result_mut().unwrap().result = None;
    let line = message_line(1, &Message::tool(vec![result]));
    assert_eq!(line, "1. [tool] function_result: no result [call_id=c]");
}

#[tokio::test]
async fn each_group_has_one_summary_in_a_long_run() {
    let compaction = with(ToolResultCompactionStrategy::new(1));
    let mut run = run_of(vec![Message::user("go")]);
    for number in 0..8 {
        let id = format!("c{number}");
        run.push(calls(&[&id]), agent_framework_core::transcript::Origin::Run);
        run.push(answer(&id), agent_framework_core::transcript::Origin::Run);
        let list = model_call(&mut run, &compaction).await;
        let summaries = texts(&list)
            .iter()
            .filter(|text| text.starts_with("[Tool results"))
            .count();
        assert_eq!(summaries, number);
        assert_eq!(list.visible().count(), 1 + number + 2);
    }
    assert_eq!(run.entries().len(), 1 + 16 + 7);
}
