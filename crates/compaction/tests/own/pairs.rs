//! Many random conversations: no strategy separates a call, its reasoning and its result.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_compaction::{
    ContextWindowCompactionStrategy, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    SummarizationStrategy, TokenBudgetComposedStrategy, ToolResultCompactionStrategy,
    TruncationStrategy,
};
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Origin, Transcript};
use agent_framework_core::types::{Content, ContentKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, Compaction, CompactionStrategy};

use crate::client::FakeClient;
use crate::talk::{answer, calls, model_call, seen, thought, with};

/// Numbers that are the same in each run of the tests.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

/// Adds the messages of one step of a conversation. The ids of calls without a result go to `open`.
pub fn step(run: &mut Transcript, dice: &mut Dice, open: &mut Vec<String>, number: usize) {
    let ids: Vec<_> = (0..=dice.roll(3))
        .map(|part| format!("c{number}_{part}"))
        .collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let mut add = |message: Message| {
        run.push(message, Origin::Run);
    };
    match dice.roll(10) {
        0 => add(Message::user(format!("question {number}"))),
        1 => add(Message::assistant(format!("answer {number}"))),
        2 => add(Message::system(format!("rule {number}"))),
        3 => {
            add(thought(&format!("thought {number}")));
            let both = [
                Content::reasoning("and"),
                Content::function_call(ids[0], "look", "{}"),
            ];
            add(Message::new(Role::ASSISTANT, both.to_vec()));
            add(answer(ids[0]));
        }
        4 => {
            add(calls(&ids));
            for id in &ids {
                add(answer(id));
            }
        }
        5 => {
            add(thought(&format!("thought {number}")));
            add(calls(&ids));
            open.extend(ids.into_iter().map(str::to_owned));
        }
        6 => {
            add(calls(&ids));
            add(Message::assistant("in between"));
            for id in ids.iter().rev() {
                add(answer(id));
            }
        }
        7 => {
            // A person answers in a later message, and the answer names only the request.
            let call = Content::function_call(ids[0], "look", "{}");
            let request = Content::approval_request(format!("r{number}"), call.clone());
            add(Message::new(Role::ASSISTANT, vec![call, request]));
            add(Message::user("wait"));
            let response = Content::approval_response(format!("r{number}"), true, None);
            add(Message::new(Role::USER, vec![response]));
            add(answer(ids[0]));
        }
        _ => {
            if !open.is_empty() {
                let place = usize::try_from(dice.roll(open.len() as u64)).unwrap();
                add(answer(&open.remove(place)));
            }
        }
    }
}

fn call_id(content: &Content) -> Option<(&str, bool)> {
    match &content.kind {
        ContentKind::FunctionCall(call) => Some((&call.call_id, true)),
        ContentKind::FunctionResult(result) => Some((&result.call_id, false)),
        _ => None,
    }
}

/// Each result that the run has is visible exactly when its call is, and reasoning stays before its call.
pub fn assert_whole(run: &Transcript, seen: &[Message], strategy: &str) {
    let ids = |messages: &[Message]| {
        let contents = messages.iter().flat_map(|message| &message.contents);
        let mut found: HashMap<String, (bool, bool)> = HashMap::new();
        for (id, is_call) in contents.filter_map(call_id) {
            let pair = found.entry(id.to_owned()).or_default();
            *(if is_call { &mut pair.0 } else { &mut pair.1 }) = true;
        }
        found
    };
    let all: Vec<_> = run
        .entries()
        .iter()
        .map(|entry| entry.message.as_ref().clone())
        .collect();
    let all_ids = ids(&all);
    for (id, pair) in ids(seen) {
        assert_eq!(pair, all_ids[&id], "{strategy} separates {id}");
    }
    for pair in all.windows(2) {
        let is_reasoning = pair[0]
            .contents
            .iter()
            .all(|content| matches!(content.kind, ContentKind::Reasoning(_)));
        if is_reasoning
            && pair[1]
                .contents
                .iter()
                .any(|content| call_id(content).is_some())
        {
            let is_seen = |message: &Message| {
                seen.iter()
                    .any(|seen| seen.message_id == message.message_id)
            };
            assert_eq!(
                is_seen(&pair[0]),
                is_seen(&pair[1]),
                "{strategy} separates reasoning: {pair:?}"
            );
        }
    }
}

/// Hides messages by chance and knows nothing of groups. The program around it must repair the list.
struct HidesAnything;

impl CompactionStrategy for HidesAnything {
    fn name(&self) -> &'static str {
        "HidesAnything"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let mut dice = Dice(messages.len() as u64);
        let old = messages.len().saturating_sub(1);
        for entry in messages.entries_mut().iter_mut().take(old) {
            if dice.roll(3) == 0 {
                entry.marks.exclude("chance");
            }
        }
        Box::pin(std::future::ready(Ok(true)))
    }
}

pub fn strategies() -> Vec<Compaction> {
    let tokens = || Arc::new(CharacterEstimate);
    let truncation = || TruncationStrategy::new(12, 6).unwrap();
    let summary = SummarizationStrategy::new(FakeClient::saying("a summary"));
    let tools = Arc::new(ToolResultCompactionStrategy::new(1));
    vec![
        with(truncation()),
        with(truncation().by_turn()),
        with(
            TruncationStrategy::new(900, 400)
                .unwrap()
                .with_tokenizer(tokens()),
        ),
        with(SlidingWindowStrategy::new(3).unwrap()),
        with(SlidingWindowStrategy::turns(1).unwrap()),
        with(SelectiveToolCallCompactionStrategy::new(1)),
        with(ToolResultCompactionStrategy::new(0)),
        with(summary),
        with(HidesAnything),
        with(TokenBudgetComposedStrategy::new(500, tokens(), vec![tools])),
        with(
            ContextWindowCompactionStrategy::new(900, 100)
                .unwrap()
                .keep_last_tool_call_groups(1),
        ),
    ]
}

#[tokio::test]
async fn no_strategy_separates_what_belongs_together() {
    for compaction in strategies() {
        let name = compaction.strategy.as_ref().unwrap().name().to_owned();
        for seed in 0..40 {
            let (mut run, mut dice, mut open) = (Transcript::new(), Dice(seed), Vec::new());
            for number in 0..30 {
                step(&mut run, &mut dice, &mut open, number);
                let list = model_call(&mut run, &compaction).await;
                let visible = seen(list.entries());
                assert!(
                    !visible.is_empty() || run.entries().is_empty() || name.contains("Selective"),
                    "{name}"
                );
                assert_eq!(
                    seen(run.entries()),
                    visible,
                    "{name}: the run and the call differ"
                );
                assert_whole(&run, &visible, &name);
            }
        }
    }
}
