//! Many random conversations with middleware and a store between the model calls. Nothing is cut, and no content is lost.

use std::collections::{HashMap, HashSet};

use agent_framework_compaction::{Phase, apply_compaction, from_groups};
use agent_framework_core::transcript::{Entry, MessageList, Transcript};
use agent_framework_core::types::{Content, ContentKind, Message};

use crate::pairs::{Dice, assert_whole, step, strategies};
use crate::talk::{model_call, seen, stored, with};

/// One change that middleware makes for one model call.
fn middleware(list: &mut MessageList, dice: &mut Dice) {
    if list.is_empty() {
        return;
    }
    let place = usize::try_from(dice.roll(list.len() as u64)).unwrap();
    match dice.roll(6) {
        0 => list.insert(place, Message::system("only now")),
        1 => list.push(Message::user("only now")),
        2 => list.change(place, |message| {
            message.contents = vec![Content::text("[removed]")];
        }),
        3 => list.replace(place, Message::assistant("[other]")),
        4 => {
            list.remove(place);
        }
        _ => {}
    }
}

/// Each hidden message with a summary leads to one summary that exists.
fn assert_nothing_lost(run: &Transcript, strategy: &str) {
    let mut by_id: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for entry in run.entries() {
        let id = entry.message.message_id.as_deref();
        by_id.entry(id.unwrap_or_default()).or_default().push(entry);
    }
    let summary = |entry: &Entry| entry.marks.group.as_ref()?.summarized_by.clone();
    for entry in run.entries().iter().filter(|entry| entry.is_excluded()) {
        let mut next = summary(entry);
        assert!(
            next.is_some() || entry.marks.exclude_reason.as_deref() != Some("summarized"),
            "{strategy} has no summary for a message"
        );
        let mut known = HashSet::new();
        while let Some(id) = next {
            let found = by_id.get(id.as_str()).map_or(&[][..], |found| found);
            assert_eq!(found.len(), 1, "{strategy}: {id}");
            assert!(known.insert(id), "{strategy}: summaries in a circle");
            next = summary(found[0]);
        }
    }
}

/// Reasoning and calls alone tell what must stay together, so the checks work on messages without the ones of middleware.
fn count_calls(messages: &[Message]) -> usize {
    let contents = messages.iter().flat_map(|message| &message.contents);
    let is_call = |content: &&Content| matches!(content.kind, ContentKind::FunctionCall(_));
    contents.filter(is_call).count()
}

#[tokio::test]
async fn a_run_stays_whole_when_middleware_and_a_store_change_its_lists() {
    let nothing = with(from_groups("nothing", |_| {}));
    let mut calls = 0;
    for compaction in strategies() {
        let name = compaction.strategy.as_ref().unwrap().name().to_owned();
        for seed in 100..130 {
            let (mut run, mut dice, mut open) = (Transcript::new(), Dice(seed), Vec::new());
            for number in 0..25 {
                step(&mut run, &mut dice, &mut open, number);
                let mut list = run.for_call();
                middleware(&mut list, &mut dice);
                apply_compaction(&mut list, &compaction, Phase::InRun)
                    .await
                    .unwrap();
                run.apply(list.take_changes());
                assert_nothing_lost(&run, &name);
                if dice.roll(3) == 0 {
                    run = stored(&run);
                }
                let mut next = run.clone();
                let list = model_call(&mut next, &nothing).await;
                let visible = seen(list.entries());
                assert_eq!(seen(next.entries()), visible, "{name}");
                assert_whole(&next, &visible, &name);
                assert_nothing_lost(&next, &name);
                calls += count_calls(&visible);
            }
        }
    }
    assert!(calls > 1000, "the conversations have calls");
}
