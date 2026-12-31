use std::sync::{Arc, Mutex};

use agent_framework_compaction::{SummarizationStrategy, select_summary_input};
use agent_framework_core::transcript::{Entry, MessageList, Tokenizer};
use agent_framework_core::types::Message;
use tracing::Level;

use crate::support::client::{FakeClient, failure};
use crate::support::logs::{at, logs_of};
use crate::support::{annotated, assistant, call, compact, hidden, is_hidden, result, user};

/// Counts letters and keeps what it counted.
#[derive(Default)]
struct Letters(Mutex<Vec<String>>);

impl Tokenizer for Letters {
    fn count(&self, text: &str) -> u64 {
        self.0.lock().unwrap().push(text.to_owned());
        text.chars().count() as u64
    }
}

fn strategy(client: Arc<FakeClient>) -> SummarizationStrategy {
    SummarizationStrategy::new(client)
        .with_target_count(2)
        .unwrap()
        .with_threshold(0)
}

fn small(client: &Arc<FakeClient>) -> SummarizationStrategy {
    let strategy = strategy(Arc::clone(client)).with_max_input_tokens(Some(1_000));
    strategy
        .unwrap()
        .with_tokenizer(Arc::new(Letters::default()))
}

/// Three questions, each with an answer.
fn talk() -> MessageList {
    annotated(vec![
        user("u1"),
        assistant("a1"),
        user("u2"),
        assistant("a2"),
        user("u3"),
        assistant("a3"),
    ])
}

fn is_summary(entry: &Entry) -> bool {
    let mark = entry.marks.group.as_ref();
    mark.is_some_and(|mark| !mark.summary_of_messages.is_empty())
}

fn summary(list: &MessageList) -> &Entry {
    let mut summaries = list.entries().iter().filter(|entry| is_summary(entry));
    let summary = summaries.next().unwrap();
    assert!(summaries.next().is_none());
    summary
}

/// The text that the only request asked about.
fn asked(client: &FakeClient) -> String {
    let requests = client.asked();
    assert_eq!(requests.len(), 1);
    requests[0][1].text()
}

#[tokio::test]
async fn test_summarization_strategy_adds_bidirectional_trace_links() {
    let mut list = talk();
    assert!(
        compact(
            &strategy(FakeClient::saying("summarized context")),
            &mut list
        )
        .await
    );

    let summary = summary(&list);
    let id = summary.message.message_id.clone().unwrap();
    let mark = summary.marks.group.as_ref().unwrap();
    assert_eq!(mark.summary_of_groups.len(), 4);
    let covered = &mark.summary_of_messages;
    assert_eq!(covered.len(), 4);
    for entry in list.entries() {
        if covered.contains(entry.message.message_id.as_ref().unwrap()) {
            let by = entry.marks.group.as_ref().unwrap().summarized_by.as_ref();
            assert_eq!(by, Some(&id));
            assert!(entry.is_excluded());
        }
    }
}

#[tokio::test]
async fn test_summarization_strategy_bounds_summary_input_to_complete_groups() {
    let client = FakeClient::saying("budgeted summary");
    let mut list = annotated(vec![
        user(&"first old ".repeat(20)),
        assistant(&"second oversized ".repeat(120)),
        user("third should wait"),
        assistant("fourth should wait"),
        user("recent user"),
        assistant("recent assistant"),
    ]);

    assert!(compact(&small(&client), &mut list).await);

    let text = asked(&client);
    assert!(text.contains("first old"));
    assert!(!text.contains("second oversized"));
    let place = |text: &str| {
        list.entries()
            .iter()
            .position(|entry| entry.message.text().starts_with(text))
            .unwrap()
    };
    let (first, oversized) = (place("first old"), place("second oversized"));
    assert!(is_hidden(&list, first));
    assert!(!is_hidden(&list, oversized));
    let covered = &summary(&list)
        .marks
        .group
        .as_ref()
        .unwrap()
        .summary_of_messages;
    let id = |place: usize| list.entries()[place].message.message_id.as_ref().unwrap();
    assert!(covered.contains(id(first)));
    assert!(!covered.contains(id(oversized)));
}

#[tokio::test]
async fn test_summarization_strategy_preserves_tool_trajectory_in_summary_input() {
    let client = FakeClient::saying("budgeted summary");
    let mut list = annotated(vec![
        user("use the tool"),
        call("call_1"),
        result("call_1", "ok"),
        assistant("tool completed"),
        user("what next"),
        assistant("here is the follow-up"),
    ]);

    assert!(compact(&strategy(Arc::clone(&client)), &mut list).await);

    let text = asked(&client);
    for part in ["tool", r#"{"value":"x"}"#, "[call_id=call_1]", "ok"] {
        assert!(text.contains(part));
    }
}

#[tokio::test]
async fn test_summarization_strategy_skips_oversized_first_group() {
    let client = FakeClient::saying("budgeted summary");
    let mut list = annotated(vec![
        user(&"oversized first group ".repeat(120)),
        assistant("small later group"),
        user("recent user"),
        assistant("recent assistant"),
    ]);

    assert!(compact(&small(&client), &mut list).await);

    let text = asked(&client);
    assert!(!text.contains("oversized first group"));
    assert!(text.contains("small later group"));
    for entry in list.entries() {
        assert_eq!(
            entry.is_excluded(),
            entry.message.text() == "small later group"
        );
    }
}

#[test]
fn test_summary_input_selection_does_not_retokenize_selected_transcript() {
    let tokenizer = Letters::default();
    let messages = [user("first"), assistant("second"), user("third")];
    let groups: Vec<Vec<&Message>> = messages.iter().map(|message| vec![message]).collect();

    let input = select_summary_input(&groups, "prompt", Some(1_000), &tokenizer);

    assert_eq!(input.groups, [0, 1, 2]);
    assert_eq!(
        input.text,
        "1. [user] first\n2. [assistant] second\n3. [user] third"
    );
    assert!(!tokenizer.0.lock().unwrap().contains(&input.text));
}

#[test]
fn test_summarization_strategy_returns_false_when_summary_generation_fails() {
    let mut list = talk();
    let strategy = strategy(FakeClient::failing());
    let (changed, lines) = logs_of(compact(&strategy, &mut list));
    assert!(!changed);
    let warnings = at(&lines, Level::WARN);
    assert!(
        warnings
            .iter()
            .any(|line| line.message().contains("summary generation failed"))
    );
    assert_eq!(hidden(&list), [false; 6]);
}

#[test]
fn test_summarization_strategy_escalates_repeated_summary_failures() {
    let mut list = talk();
    let strategy = strategy(FakeClient::failing());
    let ((), lines) = logs_of(async {
        for _ in 0..4 {
            assert!(!compact(&strategy, &mut list).await);
        }
    });
    let errors = at(&lines, Level::ERROR);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message().contains("failed 3 consecutive times"));
}

#[test]
fn test_summarization_strategy_resets_failure_escalation_after_success() {
    let client = FakeClient::new(vec![
        Err(failure()),
        Err(failure()),
        Ok("recovered summary".to_owned()),
        Err(failure()),
        Err(failure()),
    ]);
    let strategy = strategy(client);
    let (changed, lines) = logs_of(async {
        let mut changed = Vec::new();
        for _ in 0..5 {
            changed.push(compact(&strategy, &mut talk()).await);
        }
        changed
    });
    assert_eq!(changed, [false, false, true, false, false]);
    assert_eq!(at(&lines, Level::ERROR).len(), 0);
}

#[test]
fn test_summarization_strategy_returns_false_when_summary_is_empty() {
    let mut list = talk();
    let strategy = strategy(FakeClient::saying("   "));
    let (changed, lines) = logs_of(compact(&strategy, &mut list));
    assert!(!changed);
    let warnings = at(&lines, Level::WARN);
    assert!(
        warnings
            .iter()
            .any(|line| line.message().contains("returned no text"))
    );
    assert_eq!(hidden(&list), [false; 6]);
}

#[tokio::test]
async fn test_summarization_strategy_summary_has_full_annotations() {
    let mut list = talk();
    assert!(
        compact(
            &strategy(FakeClient::saying("summarized context")),
            &mut list
        )
        .await
    );
    let summary = summary(&list);
    let mark = summary.marks.group.as_ref().unwrap();
    assert_ne!(mark.id, "");
    assert!(!mark.has_reasoning);
    assert_ne!(mark.summary_of_messages, [""; 0]);
    assert!(!summary.is_excluded());
}
