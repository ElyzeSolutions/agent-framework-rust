//! Pins, turns, and strategies of a program.

use std::sync::Arc;

use agent_framework_compaction::{
    ContextWindowCompactionStrategy, GroupRef, Phase, SelectiveToolCallCompactionStrategy,
    SlidingWindowStrategy, SummarizationStrategy, TokenBudgetComposedStrategy,
    ToolResultCompactionStrategy, TruncationStrategy, apply_compaction, from_groups,
};
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{CharacterEstimate, GroupKind, MessageList};
use agent_framework_core::types::{Content, Message, Role};

use crate::client::FakeClient;
use crate::talk::{answer, calls, hidden, texts, with};

/// Three turns. The second one uses a tool.
fn talk() -> MessageList {
    MessageList::from(vec![
        Message::system("rules"),
        Message::user("first"),
        Message::assistant("one"),
        Message::user("second"),
        calls(&["pinned"]),
        answer("pinned"),
        Message::assistant("two"),
        Message::user("third"),
        Message::assistant("three"),
    ])
}

fn is_pinned(group: &GroupRef<'_>) -> bool {
    group
        .messages()
        .any(|message| message.contents == answer("pinned").contents)
}

#[tokio::test]
async fn a_pinned_group_stays_with_each_strategy() {
    let client = FakeClient::saying("a summary");
    let window = ContextWindowCompactionStrategy::new(100, 0).unwrap();
    let summary = SummarizationStrategy::new(client)
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let budget = TokenBudgetComposedStrategy::new(1, Arc::new(CharacterEstimate), vec![]);
    let strategies: Vec<Box<dyn CompactionStrategy>> = vec![
        Box::new(TruncationStrategy::new(1, 1).unwrap().pin(is_pinned)),
        Box::new(SlidingWindowStrategy::new(1).unwrap().pin(is_pinned)),
        Box::new(SelectiveToolCallCompactionStrategy::new(0).pin(is_pinned)),
        Box::new(ToolResultCompactionStrategy::new(0).pin(is_pinned)),
        Box::new(window.keep_last_tool_call_groups(0).pin(is_pinned)),
        Box::new(summary.pin(is_pinned)),
        Box::new(budget.pin(is_pinned)),
    ];
    for strategy in strategies {
        let mut list = talk();
        strategy.compact(&mut list).await.unwrap();
        let entries = list.entries().iter();
        let pinned =
            entries.filter(|entry| !entry.is_excluded() && !entry.message.contents.is_empty());
        let has_result = pinned
            .into_iter()
            .any(|entry| entry.message.contents == answer("pinned").contents);
        assert!(has_result, "{}", strategy.name());
    }
}

#[test]
fn truncation_can_hide_whole_turns() {
    let mut list = talk();
    let strategy = TruncationStrategy::new(8, 6).unwrap();
    assert!(strategy.clone().compact_now(&mut list));
    assert_eq!(
        hidden(list.entries()),
        [1, 2, 3],
        "without turns, an answer stays without its question"
    );

    let mut list = talk();
    assert!(strategy.by_turn().compact_now(&mut list));
    assert_eq!(hidden(list.entries()), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_turn_that_waits_stays_as_a_whole() {
    let mut messages = vec![Message::user("delete it"), calls(&["open"])];
    messages.extend([
        Message::user("hello"),
        Message::assistant("hi"),
        Message::user("now"),
    ]);
    let mut list = MessageList::from(messages.clone());
    assert!(
        TruncationStrategy::new(1, 1)
            .unwrap()
            .by_turn()
            .compact_now(&mut list)
    );
    assert_eq!(hidden(list.entries()), [2, 3]);

    let mut list = MessageList::from(messages);
    assert!(
        SlidingWindowStrategy::turns(1)
            .unwrap()
            .compact_now(&mut list)
    );
    assert_eq!(hidden(list.entries()), [2, 3]);
}

#[test]
fn a_window_can_keep_turns() {
    let mut list = talk();
    assert!(
        SlidingWindowStrategy::turns(2)
            .unwrap()
            .compact_now(&mut list)
    );
    assert_eq!(hidden(list.entries()), [1, 2]);
    assert!(
        !SlidingWindowStrategy::turns(2)
            .unwrap()
            .compact_now(&mut list)
    );
}

#[test]
fn a_program_can_write_a_strategy_with_groups() {
    let strategy = from_groups("OneLine", |groups| {
        let old = groups
            .visible()
            .filter(|group| group.kind() == GroupKind::ToolCall);
        let old: Vec<_> = old.map(|group| group.index()).collect();
        groups.summarize(&old, "short", "I used a tool.", "my_reason");
    });
    let mut list = talk();
    assert!(strategy.compact_now(&mut list));
    assert_eq!(texts(&list)[4], "I used a tool.");
    assert!(!strategy.compact_now(&mut list));
}

#[tokio::test]
async fn a_message_without_a_link_is_not_lost() {
    // The strategy hides a message of middleware and writes a note, but it does not say what the note stands for.
    let strategy = with(from_groups("Forgets", |groups| {
        groups.exclude(0, "old");
    }));
    let mut run = crate::talk::run_of(vec![
        Message::user("question"),
        Message::assistant("answer"),
    ]);
    let mut list = run.for_call();
    list.insert(0, Message::user("only for this call"));
    apply_compaction(&mut list, &strategy, Phase::InRun)
        .await
        .unwrap();
    assert_eq!(texts(&list), ["question", "answer"]);
    run.apply(list.take_changes());
    assert_eq!(hidden(run.entries()), [0; 0]);
}

/// A call with an id of the provider and one of the framework, and its result.
fn call_and_result(id: &str, call_id: &str, tool: &str, text: &str) -> [Content; 2] {
    let mut call = Content::function_call(call_id, tool, "{}");
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    let mut result = Content::function_result(call_id, text);
    result.as_function_result_mut().unwrap().id = Some(id.to_owned());
    [call, result]
}

#[test]
fn each_result_has_the_name_of_its_own_call() {
    let [weather, sunny] = call_and_result("1", "x", "weather", "sunny");
    let [balance, hundred] = call_and_result("2", "x", "balance", "100");
    // The order of the results does not count.
    for (results, text) in [
        (
            [&sunny, &hundred],
            "[Tool results: weather: sunny; balance: 100]",
        ),
        (
            [&hundred, &sunny],
            "[Tool results: balance: 100; weather: sunny]",
        ),
    ] {
        let calls = vec![weather.clone(), balance.clone()];
        let mut list = MessageList::from(vec![
            Message::new(Role::ASSISTANT, calls),
            Message::tool(results.map(Clone::clone).to_vec()),
        ]);
        assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
        assert_eq!(texts(&list), [text]);
    }
}

/// Without ids of the framework, the first result belongs to the first call.
#[test]
fn results_with_one_id_have_the_order_of_their_calls() {
    let call = |tool: &str| Content::function_call("x", tool, "{}");
    let result = |text: &str| Content::function_result("x", text);
    let mut list = MessageList::from(vec![
        Message::new(Role::ASSISTANT, vec![call("weather"), call("balance")]),
        Message::tool(vec![result("sunny"), result("100")]),
    ]);
    assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
    let text = "[Tool results: weather: sunny; balance: 100]";
    assert_eq!(texts(&list), [text]);
}
