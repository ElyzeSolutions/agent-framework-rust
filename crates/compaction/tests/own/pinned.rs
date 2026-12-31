//! Messages that a program pins, and the turns that a program names.

use std::sync::Arc;

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, ContextWindowCompactionStrategy,
    SelectiveToolCallCompactionStrategy, SlidingWindowStrategy, SummarizationStrategy,
    TokenBudgetComposedStrategy, ToolResultCompactionStrategy, TruncationStrategy,
    UnloadSkillsCompactionStrategy, from_groups,
};
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Transcript};
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{BoxFuture, CompactionStrategy};

use crate::client::FakeClient;
use crate::talk::{answer, calls, hidden, model_call, run_of, texts, with};

/// Hides everything and knows nothing of groups or pins.
struct HideAll;

impl CompactionStrategy for HideAll {
    fn name(&self) -> &'static str {
        "HideAll"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        for entry in messages.entries_mut() {
            entry.marks.exclude("all");
        }
        Box::pin(std::future::ready(Ok(true)))
    }
}

fn pinned_at(messages: Vec<Message>, place: usize) -> MessageList {
    let mut list = run_of(messages).for_call();
    list.entries_mut()[place].marks.pinned = true;
    list
}

fn talk() -> Vec<Message> {
    vec![
        Message::system("rules"),
        Message::user("old question"),
        calls(&["a"]),
        answer("a"),
        Message::assistant("old answer"),
        Message::user("next question"),
        calls(&["b"]),
        answer("b"),
        Message::assistant("next answer"),
        Message::user("new question"),
    ]
}

pub fn strict_strategies() -> Vec<Arc<dyn CompactionStrategy>> {
    let summary = SummarizationStrategy::new(FakeClient::saying("short"))
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let truncation = TruncationStrategy::new(1, 1)
        .unwrap()
        .preserve_system(false);
    vec![
        Arc::new(truncation),
        Arc::new(SlidingWindowStrategy::new(1).unwrap()),
        Arc::new(SelectiveToolCallCompactionStrategy::new(0)),
        Arc::new(ToolResultCompactionStrategy::new(0)),
        Arc::new(summary),
        Arc::new(TokenBudgetComposedStrategy::new(
            1,
            Arc::new(CharacterEstimate),
            Vec::new(),
        )),
        Arc::new(ContextWindowCompactionStrategy::new(10, 5).unwrap()),
        Arc::new(UnloadSkillsCompactionStrategy::new()),
        Arc::new(from_groups("each_group", |groups| {
            for index in 0..groups.len() {
                groups.exclude(index, "old");
            }
        })),
        Arc::new(HideAll),
    ]
}

#[tokio::test]
async fn no_strategy_hides_a_pinned_message_or_its_group() {
    for strategy in strict_strategies() {
        for place in 0..talk().len() {
            let mut list = pinned_at(talk(), place);
            strategy.compact(&mut list).await.unwrap();
            // A strategy without groups alone needs the run around it.
            let compaction = agent_framework_core::Compaction {
                strategy: Some(Arc::clone(&strategy)),
                tokenizer: None,
            };
            let phase = agent_framework_compaction::Phase::InRun;
            agent_framework_compaction::apply_compaction(&mut list, &compaction, phase)
                .await
                .unwrap();
            let group: &[usize] = match place {
                2 | 3 => &[2, 3],
                6 | 7 => &[6, 7],
                _ => &[place],
            };
            let messages = talk();
            for index in group {
                let shown = list
                    .visible()
                    .any(|message| message.contents == messages[*index].contents);
                assert!(shown, "{} hides {index}", strategy.name());
            }
        }
    }
}

#[tokio::test]
async fn a_summary_does_not_cover_a_pinned_message() {
    let client = FakeClient::saying("short");
    let strategy = SummarizationStrategy::new(Arc::clone(&client) as _)
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let messages = ["one", "two", "three", "four"].map(Message::user).to_vec();
    let mut list = pinned_at(messages, 1);
    assert!(strategy.compact(&mut list).await.unwrap());
    assert_eq!(texts(&list), ["short", "two", "four"]);
    assert!(!client.asked()[0][1].text().contains("two"));
}

#[tokio::test]
async fn a_message_that_a_program_pins_later_comes_back() {
    let compaction = with(SlidingWindowStrategy::new(1).unwrap());
    let mut run = run_of(["one", "two", "three"].map(Message::user).to_vec());
    model_call(&mut run, &compaction).await;
    assert_eq!(hidden(run.entries()), [0, 1]);

    let mut list = run.for_call();
    list.entries_mut()[0].marks.pinned = true;
    agent_framework_compaction::apply_compaction(
        &mut list,
        &compaction,
        agent_framework_compaction::Phase::InRun,
    )
    .await
    .unwrap();
    assert_eq!(texts(&list), ["one", "three"]);
}

#[tokio::test]
async fn a_pinned_request_for_compaction_stays() {
    let strategy = AgentTriggeredCompactionStrategy::new(SlidingWindowStrategy::new(1).unwrap());
    let strategy = strategy.unwrap().exclude_trigger(true);
    let call = Content::function_call("t", "compact_context", "{}");
    let messages = vec![
        Message::user("one"),
        Message::user("two"),
        Message::new(Role::ASSISTANT, vec![call]),
        answer("t"),
    ];
    let mut list = pinned_at(messages.clone(), 3);
    strategy.compact(&mut list).await.unwrap();
    assert_eq!(hidden(list.entries()), [0]);

    let mut list = run_of(messages).for_call();
    strategy.compact(&mut list).await.unwrap();
    assert_eq!(hidden(list.entries()), [0, 2, 3]);
}

#[tokio::test]
async fn a_named_turn_keeps_its_messages_together() {
    // In one turn a person adds a second message after the first answer.
    let turns = ["1", "1", "1", "1", "2", "2"];
    let mut run: Transcript = run_of(vec![
        Message::user("question"),
        Message::assistant("half an answer"),
        Message::user("and this"),
        Message::assistant("the answer"),
        Message::user("next"),
        Message::assistant("done"),
    ]);
    let last_turns = |count: usize| {
        from_groups("last_turns", move |groups| {
            let last = groups.iter().map(|group| group.turn()).max().unwrap();
            let old = groups
                .visible()
                .filter(|group| group.turn() + count <= last);
            let old: Vec<_> = old.map(|group| group.index()).collect();
            for index in old {
                groups.exclude(index, "old_turn");
            }
        })
    };
    let mut list = run.for_call();
    for (entry, turn) in list.entries_mut().iter_mut().zip(turns) {
        entry.marks.turn = Some(turn.to_owned());
    }
    assert!(!last_turns(2).compact_now(&mut list));
    assert!(last_turns(1).compact_now(&mut list));
    assert_eq!(texts(&list), ["next", "done"]);

    // Without names, each question starts a turn.
    let list = model_call(&mut run, &with(last_turns(2))).await;
    assert_eq!(texts(&list), ["and this", "the answer", "next", "done"]);
}
