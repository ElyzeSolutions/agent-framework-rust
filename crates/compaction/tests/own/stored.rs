//! Lists where the marks and the messages do not agree: stored histories, strategies of a program, and messages that middleware
//! changed. The model always gets a call with its result, and no content is lost.

use agent_framework_compaction::{
    Phase, RequestCounter, SlidingWindowStrategy, SummarizationStrategy,
    ToolResultCompactionStrategy, apply_compaction, from_groups,
};
use agent_framework_core::transcript::{
    CharacterEstimate, Entry, GroupKind, GroupMark, MessageList, Origin, Transcript,
};
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{
    BoxFuture, ChatOptions, ChatRequest, Compaction, CompactionContext, CompactionStrategy,
};
use std::sync::Arc;

use crate::client::FakeClient;
use crate::logs::logs_of;
use crate::talk::{answer, calls, hidden, model_call, run_of, stored, texts, thought, with};

/// Works on the entries, as a program can do it that knows nothing of groups.
struct ByHand(fn(&mut Vec<Entry>));

impl CompactionStrategy for ByHand {
    fn name(&self) -> &'static str {
        "ByHand"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        (self.0)(messages.entries_mut());
        Box::pin(std::future::ready(Ok(true)))
    }
}

fn nothing() -> Compaction {
    with(from_groups("nothing", |_| {}))
}

fn talk() -> Vec<Message> {
    vec![
        Message::user("one"),
        thought("t"),
        calls(&["a", "b"]),
        answer("a"),
        Message::user("two"),
        answer("b"),
        Message::user("three"),
    ]
}

/// A run with groups, where these messages are hidden.
fn cut(places: &[usize]) -> Transcript {
    let mut list = run_of(talk()).for_call();
    agent_framework_compaction::annotate(&mut list, Some(&CharacterEstimate));
    for place in places {
        list.entries_mut()[*place].marks.exclude("old");
    }
    let mut run = Transcript::new();
    run.extend(list);
    run
}

#[tokio::test]
async fn a_stored_history_never_shows_a_part_of_a_group() {
    // Python can store such a history: a result came after its call was hidden.
    for places in [&[1, 2][..], &[2, 3], &[3], &[5], &[1], &[2]] {
        let mut run = cut(places);
        let list = model_call(&mut run, &nothing()).await;
        assert_eq!(hidden(list.entries()), [0; 0], "{places:?}");
        assert_eq!(hidden(run.entries()), [0; 0], "{places:?}");
    }
    let mut run = cut(&[1, 2, 3, 5]);
    let list = model_call(&mut run, &nothing()).await;
    assert_eq!(hidden(list.entries()), [1, 2, 3, 5]);
}

#[tokio::test]
async fn a_cut_group_is_whole_also_without_a_strategy_and_without_marks() {
    let mut messages = talk();
    let hides = &mut messages[2].additional_properties;
    hides.insert("_excluded".to_owned(), true.into());
    let mut run = run_of(messages.clone());
    let compaction = Compaction {
        strategy: None,
        tokenizer: None,
    };
    let list = model_call(&mut run, &compaction).await;
    assert_eq!(hidden(list.entries()), [0; 0]);

    let mut request = ChatRequest::new(messages, ChatOptions::default());
    RequestCounter::new(Arc::new(CharacterEstimate)).count(&mut request);
    assert_eq!(hidden(request.messages.entries()), [0; 0]);
}

#[tokio::test]
async fn a_strategy_of_a_program_cannot_cut_a_group() {
    let only: [fn(&mut Vec<Entry>); 4] = [
        |entries| entries[1].marks.exclude("reasoning"),
        |entries| entries[2].marks.exclude("call"),
        |entries| entries[3].marks.exclude("result"),
        |entries| entries[5].marks.exclude("late result"),
    ];
    for rule in only {
        let mut run = run_of(talk());
        let mut list = run.for_call();
        let compaction = Compaction {
            strategy: Some(Arc::new(ByHand(rule))),
            tokenizer: Some(Arc::new(CharacterEstimate)),
        };
        let outcome = apply_compaction(&mut list, &compaction, Phase::InRun)
            .await
            .unwrap();
        run.apply(list.take_changes());
        assert_eq!(hidden(list.entries()), [0; 0]);
        assert_eq!(hidden(run.entries()), [0; 0]);
        // The numbers say what the model really gets.
        assert_eq!(outcome.messages_after, 7);
        assert_eq!(outcome.tokens_after, outcome.tokens_before);
    }
}

#[tokio::test]
async fn the_numbers_count_a_pinned_message_that_comes_back() {
    let mut list = run_of(["a", "b"].map(Message::user).to_vec()).for_call();
    list.entries_mut()[0].marks.pinned = true;
    let hide_all = ByHand(|entries| {
        for entry in entries {
            entry.marks.exclude("all");
        }
    });
    let outcome = apply_compaction(&mut list, &with(hide_all), Phase::InRun)
        .await
        .unwrap();
    assert_eq!(texts(&list), ["a"]);
    assert_eq!(outcome.messages_after, 1);
}

#[tokio::test]
async fn a_call_that_middleware_hides_in_one_call_keeps_its_result_later() {
    let mut run = run_of(talk());
    let compaction = with(SlidingWindowStrategy::new(3).unwrap());
    // The groups come from a list where the call is a text.
    let mut list = run.for_call();
    list.change(2, |message| {
        message.contents = vec![Content::text("[removed]")];
    });
    apply_compaction(&mut list, &nothing(), Phase::InRun)
        .await
        .unwrap();
    run.apply(list.take_changes());
    // The next list has the call again. The late result makes its group new, so all of it stays.
    let list = model_call(&mut run, &compaction).await;
    let ids: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| entry.marks.group.clone().unwrap().id)
        .collect();
    assert!(
        [2, 3, 5].iter().all(|place| ids[*place] == ids[1]),
        "{ids:?}"
    );
    let shown = |place: usize| !list.entries()[place].is_excluded();
    assert!([2, 3, 5].iter().all(|place| shown(*place) == shown(1)));
}

fn summary_of(id: &str, covers: &[&Entry]) -> Entry {
    let mut entry = Entry::new(
        Message::assistant("new summary").with_id(id),
        Origin::ThisCall,
    );
    let mut mark = GroupMark::new("", GroupKind::AssistantText, 0, false);
    let ids = covers
        .iter()
        .map(|entry| entry.message.message_id.clone().unwrap());
    mark.summary_of_messages = ids.collect();
    entry.marks.group = Some(mark);
    entry
}

#[test]
fn a_summary_with_an_id_that_exists_does_not_hide_its_sources() {
    let old = Message::assistant("old summary").with_id("summary_3");
    let mut run = run_of(vec![old, Message::user("a"), Message::user("b")]);
    // It makes its id from the length of the list, as Python does.
    let strategy = ByHand(|entries| {
        let id = format!("summary_{}", entries.len());
        let summary = summary_of(&id, &[&entries[1]]);
        entries[1].marks.exclude("summarized");
        entries[1].marks.group.as_mut().unwrap().summarized_by = Some(id);
        entries.insert(1, summary);
    });
    let mut list = run.for_call();
    let (outcome, lines) =
        logs_of(async { apply_compaction(&mut list, &with(strategy), Phase::InRun).await });
    outcome.unwrap();
    run.apply(list.take_changes());
    // The run cannot know which message the link means. So it keeps the source.
    assert_eq!(texts(&run.for_call()), ["old summary", "a", "b"]);
    assert!(
        lines
            .iter()
            .any(|line| line.message().contains("Rejected 1 compaction summary"))
    );
}

#[tokio::test]
async fn a_prepared_summary_never_covers_other_messages() {
    let strategy = SummarizationStrategy::new(FakeClient::saying("short"));
    let strategy = strategy.with_target_count(1).unwrap().with_threshold(0);
    let context = CompactionContext::default();
    let mut run = run_of(["one", "two", "three"].map(Message::user).to_vec());
    // The messages have no ids. A list with one message more would give them other ids.
    let prepared = strategy.prepare(run.for_call(), &context).await.unwrap();
    assert_eq!(prepared, None);
    model_call(&mut run, &nothing()).await;
    let prepared = strategy
        .prepare(run.for_call(), &context)
        .await
        .unwrap()
        .unwrap();
    let mut list = run.for_call();
    list.insert(0, Message::user("only now"));
    assert!(strategy.apply(&prepared, &mut list));
    assert_eq!(texts(&list), ["only now", "short", "three"]);
}

#[tokio::test]
async fn a_history_that_goes_through_a_store_after_each_call_has_each_summary_once() {
    let client = FakeClient::new(
        (0..20)
            .map(|number| Ok(format!("summary {number}")))
            .collect(),
    );
    let summaries = SummarizationStrategy::new(client);
    for compaction in [with(ToolResultCompactionStrategy::new(1)), with(summaries)] {
        let mut run = Transcript::new();
        for number in 0..12 {
            let id = format!("c{number}");
            for message in [
                Message::user(format!("q{number}")),
                thought("t"),
                calls(&[&id]),
            ] {
                run.push(message, Origin::Input);
            }
            run = stored(&run);
            model_call(&mut run, &compaction).await;
            run = stored(&run);
            run.push(answer(&id), Origin::Run);
            let before = model_call(&mut run, &compaction).await;
            let again = model_call(&mut stored(&run), &nothing()).await;
            assert_eq!(texts(&again), texts(&before), "{number}");
            let mut ids: Vec<_> = run
                .entries()
                .iter()
                .map(|e| e.message.message_id.clone())
                .collect();
            let all = ids.len();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), all, "{number}");
        }
        assert!(run.entries().iter().any(|entry| {
            entry.message.role == Role::ASSISTANT && entry.message.text().contains("esult")
                || entry.message.text().starts_with("summary")
        }));
    }
}
