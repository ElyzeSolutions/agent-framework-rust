//! Summaries that a program makes beside the run.

use std::sync::Arc;

use agent_framework_compaction::{SummarizationStrategy, TokenBudgetComposedStrategy};
use agent_framework_core::transcript::{CharacterEstimate, Origin, Transcript};
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{CompactionContext, CompactionStrategy, PreparedCompaction};

use crate::client::FakeClient;
use crate::talk::{answer, calls, hidden, run_of, texts};

fn strategy(text: &str) -> SummarizationStrategy {
    SummarizationStrategy::new(FakeClient::saying(text))
        .with_target_count(2)
        .unwrap()
        .with_threshold(4)
}

/// The messages have ids, as after each run with compaction.
fn talk() -> Transcript {
    let messages = [
        Message::user("one"),
        calls(&["a"]),
        answer("a"),
        Message::assistant("two"),
        Message::user("three"),
    ];
    let numbered = messages.into_iter().enumerate();
    run_of(
        numbered
            .map(|(number, message)| message.with_id(format!("m{number}")))
            .collect(),
    )
}

async fn prepare(strategy: &dyn CompactionStrategy, run: &Transcript) -> PreparedCompaction {
    let context = CompactionContext::default();
    let prepared = strategy.prepare(run.for_call(), &context).await.unwrap();
    prepared.unwrap()
}

#[tokio::test]
async fn a_summary_is_ready_before_a_request_needs_it() {
    let strategy = strategy("short");
    let mut run = talk();
    // Five messages are too few for the strategy itself.
    let mut list = run.for_call();
    assert!(!strategy.compact(&mut list).await.unwrap());
    let prepared = prepare(&strategy, &run).await;
    assert_eq!(prepared.summary.text(), "short");
    assert_eq!(prepared.covers.len(), 3);
    assert_eq!(hidden(run.entries()), [0; 0]);

    // The conversation goes on, and a later request uses the summary.
    run.push(Message::assistant("four"), Origin::Run);
    let mut list = run.for_call();
    assert!(strategy.apply(&prepared, &mut list));
    assert_eq!(texts(&list), ["short", "two", "three", "four"]);
    run.apply(list.take_changes());
    assert_eq!(texts(&run.for_call()), ["short", "two", "three", "four"]);
    assert_eq!(run.entries().len(), 7);

    // The second time there is nothing to cover any more.
    let mut list = run.for_call();
    assert!(!strategy.apply(&prepared, &mut list));
    assert_eq!(list.take_changes().len(), 0);
}

#[tokio::test]
async fn a_summary_that_does_not_fit_any_more_changes_nothing() {
    let strategy = strategy("short");
    let mut run = talk();
    let prepared = prepare(&strategy, &run).await;

    // A program pinned a result. Then its call must stay too.
    let mut list = run.for_call();
    list.entries_mut()[2].marks.pinned = true;
    assert!(!strategy.apply(&prepared, &mut list));
    assert_eq!(texts(&list), texts(&run.for_call()));

    // The summary covers only a part of a call and its result.
    let part = PreparedCompaction::new(prepared.summary.clone(), prepared.covers[..2].to_vec());
    assert!(!strategy.apply(&part, &mut run.for_call()));

    // Another strategy hid a message.
    let mut list = run.for_call();
    list.entries_mut()[0].marks.exclude("old");
    assert!(!strategy.apply(&prepared, &mut list));
    run.apply(list.take_changes());

    // It is a summary of another conversation.
    let mut other = run_of(vec![Message::user("one").with_id("other")]).for_call();
    assert!(!strategy.apply(&prepared, &mut other));
}

/// A host can give the same id to two messages. The model must see the later question.
#[tokio::test]
async fn a_later_question_with_the_id_of_an_old_one_stays() {
    let strategy = strategy("short");
    let mut run = talk();
    let prepared = prepare(&strategy, &run).await;
    run.push(Message::assistant("four").with_id("m5"), Origin::Run);
    run.push(Message::user("new question").with_id("m0"), Origin::Input);
    let mut list = run.for_call();
    assert!(!strategy.apply(&prepared, &mut list));
    assert_eq!(texts(&list), texts(&run.for_call()));
    assert_eq!(list.take_changes().len(), 0);

    // Nobody asks the model for a summary that cannot fit.
    let context = CompactionContext::default();
    let again = strategy.prepare(run.for_call(), &context).await.unwrap();
    assert_eq!(again, None);
}

#[tokio::test]
async fn a_budget_prepares_with_its_strategies_from_half_of_it_on() {
    let budget = |tokens: u64| {
        let strategies: Vec<Arc<dyn CompactionStrategy>> = vec![Arc::new(strategy("short"))];
        TokenBudgetComposedStrategy::new(tokens, Arc::new(CharacterEstimate), strategies)
    };
    let context = CompactionContext::default();
    let run = talk();
    let early = budget(100_000).prepare(run.for_call(), &context).await;
    assert_eq!(early.unwrap(), None);
    let strategy = budget(100);
    let prepared = prepare(&strategy, &run).await;
    let mut list = run.for_call();
    assert!(strategy.apply(&prepared, &mut list));
    assert_eq!(texts(&list), ["short", "two", "three"]);
}

#[tokio::test]
async fn a_failed_summary_prepares_nothing() {
    let failing = SummarizationStrategy::new(FakeClient::failing())
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let context = CompactionContext::default();
    let answer = failing.prepare(talk().for_call(), &context).await.unwrap();
    assert_eq!(answer, None);

    // Somebody stopped the work. The caller must learn that.
    let stopped = agent_framework_core::types::Error::new(ErrorKind::Cancelled, "stop");
    let stopped = SummarizationStrategy::new(FakeClient::new(vec![Err(stopped)]))
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let answer = stopped.prepare(talk().for_call(), &context).await;
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::Cancelled);
}
