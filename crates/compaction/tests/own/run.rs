//! What a run learns from the list of one model call.

use std::collections::HashSet;

use agent_framework_compaction::{
    Phase, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy, SummarizationStrategy,
    ToolResultCompactionStrategy, apply_compaction,
};
use agent_framework_core::Compaction;
use agent_framework_core::transcript::{MessageList, Origin, Transcript};
use agent_framework_core::types::Message;
use tracing::Level;

use crate::client::FakeClient;
use crate::logs::{at, logs_of};
use crate::talk::{answer, calls, hidden, model_call, run_of, seen, texts, thought, with};

fn summarize() -> Compaction {
    let strategy = SummarizationStrategy::new(FakeClient::saying("a summary"));
    with(strategy.with_target_count(1).unwrap().with_threshold(0))
}

fn talk() -> Transcript {
    run_of(vec![
        Message::user("a"),
        Message::assistant("b"),
        Message::user("c"),
    ])
}

#[tokio::test]
async fn a_call_keeps_its_reasoning_when_older_calls_go() {
    let compaction = with(SelectiveToolCallCompactionStrategy::new(5));
    let mut run = run_of(vec![Message::user("go")]);
    for number in 1..=9 {
        let id = format!("c{number}");
        for message in [thought(&format!("t{number}")), calls(&[&id]), answer(&id)] {
            run.push(message, Origin::Run);
        }
        let list = model_call(&mut run, &compaction).await;
        let seen = seen(list.entries());
        assert_eq!(seen.len(), 1 + 3 * number.min(5));
        for (place, number) in (number.saturating_sub(4).max(1)..=number).enumerate() {
            let id = format!("c{number}");
            let group = &seen[1 + 3 * place..][..3];
            assert_eq!(group[0].contents, thought(&format!("t{number}")).contents);
            assert_eq!(group[1].contents, calls(&[&id]).contents);
            assert_eq!(group[2].contents, answer(&id).contents);
        }
        // The next call starts with the same messages.
        assert_eq!(self::seen(run.entries()), seen);
    }
}

#[test]
fn a_summary_of_a_message_of_one_call_does_not_reach_the_run() {
    let mut run = talk();
    let mut list = run.for_call();
    list.insert(0, Message::user("only for this call"));
    let (answer, lines) = logs_of(apply_compaction(&mut list, &summarize(), Phase::InRun));
    assert!(answer.unwrap().changed);
    assert_eq!(
        texts(&list),
        ["a summary", "c"],
        "this call uses the summary"
    );
    let warnings = at(&lines, Level::WARN);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].fields["compaction_rejected_summary_count"], "1");

    run.apply(list.take_changes());
    assert_eq!(run.entries().len(), 3);
    assert_eq!(hidden(run.entries()), [0; 0]);
}

#[tokio::test]
async fn a_summary_of_a_changed_message_covers_the_original() {
    let mut run = talk();
    let mut list = run.for_call();
    list.replace(0, Message::user("a without a name"));
    apply_compaction(&mut list, &summarize(), Phase::InRun)
        .await
        .unwrap();
    assert_eq!(texts(&list), ["a summary", "c"]);
    run.apply(list.take_changes());
    assert_eq!(texts(&run.for_call()), ["a summary", "c"]);
    let originals = run.entries().iter().filter(|entry| entry.is_excluded());
    let originals: Vec<_> = originals.map(|entry| entry.message.text()).collect();
    assert_eq!(originals, ["a", "b"]);
}

#[tokio::test]
async fn a_strategy_inside_of_another_one_records_its_summary_one_time() {
    let mut run = run_of(vec![
        Message::user("go"),
        calls(&["a"]),
        answer("a"),
        calls(&["b"]),
        answer("b"),
    ]);
    let mut list = run.for_call();
    for keep_last in [1, 0] {
        let strategy = with(ToolResultCompactionStrategy::new(keep_last));
        apply_compaction(&mut list, &strategy, Phase::InRun)
            .await
            .unwrap();
    }
    run.apply(list.take_changes());
    assert_eq!(
        texts(&run.for_call()),
        [
            "go",
            "[Tool results: look: result of a]",
            "[Tool results: look: result of b]"
        ]
    );
    assert_eq!(run.entries().len(), 7);
}

#[tokio::test]
async fn a_message_whose_summary_is_lost_comes_back() {
    let mut run = talk();
    model_call(&mut run, &summarize()).await;
    run.entries_mut()
        .retain(|entry| entry.message.text() != "a summary");
    assert_eq!(texts(&run.for_call()), ["c"]);
    let list = model_call(&mut run, &with(SelectiveToolCallCompactionStrategy::new(1))).await;
    assert_eq!(texts(&list), ["a", "b", "c"]);
}

#[tokio::test]
async fn a_run_goes_on_when_the_summary_fails() {
    let strategy = SummarizationStrategy::new(FakeClient::failing());
    let strategy = with(strategy.with_target_count(1).unwrap().with_threshold(0));
    let mut run = talk();
    assert_eq!(
        texts(&model_call(&mut run, &strategy).await),
        ["a", "b", "c"]
    );
}

#[tokio::test]
async fn a_new_message_never_gets_the_id_of_a_message_that_middleware_removed() {
    let changes: [fn(&mut MessageList); 4] = [
        |list| {
            list.remove(1);
        },
        |list| list.replace(1, Message::user("other")),
        |list| list.change(1, |message| message.message_id = None),
        MessageList::clear,
    ];
    for change in changes {
        let mut run = run_of(["one", "two"].map(Message::user).to_vec());
        let compaction = with(SlidingWindowStrategy::new(5).unwrap());
        model_call(&mut run, &compaction).await;
        run.push(Message::user("three"), Origin::Run);
        let mut list = run.for_call();
        change(&mut list);
        apply_compaction(&mut list, &compaction, Phase::InRun)
            .await
            .unwrap();
        run.apply(list.take_changes());
        model_call(&mut run, &compaction).await;
        let ids: HashSet<_> = run
            .entries()
            .iter()
            .map(|e| e.message.message_id.clone())
            .collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
    }
}
