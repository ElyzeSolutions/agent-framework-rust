//! Conversations with a strange form. The expected answers are those of Python 1.29.0.

use std::sync::Arc;

use agent_framework_compaction::{
    SelectiveToolCallCompactionStrategy, SlidingWindowStrategy, ToolResultCompactionStrategy,
    TruncationStrategy, annotate, message_line,
};
use agent_framework_core::transcript::{MessageList, Tokenizer};
use agent_framework_core::types::{Content, ContentKind, Message, Role};
use agent_framework_core::{Compaction, CompactionStrategy};
use serde_json::json;

use crate::pinned::strict_strategies;
use crate::talk::{answer, calls, hidden, model_call, run_of, texts, thought};

/// The messages with the ids `m0`, `m1` and so on.
fn numbered(messages: Vec<Message>) -> MessageList {
    let numbered = messages.into_iter().enumerate();
    numbered
        .map(|(number, message)| message.with_id(format!("m{number}")))
        .collect()
}

fn says(role: &'static str, contents: Vec<Content>) -> Message {
    Message::new(Role::from(role), contents)
}

/// The number of the first message of each group, for each message.
fn groups(messages: Vec<Message>) -> Vec<usize> {
    let mut list = numbered(messages);
    annotate(&mut list, None);
    let id = |entry: &agent_framework_core::transcript::Entry| {
        entry.marks.group.as_ref().unwrap().id.clone()
    };
    let ids = list.entries().iter().map(id);
    ids.map(|id| id.strip_prefix("group_m").unwrap().parse().unwrap())
        .collect()
}

/// What the model sees after each of four strategies: the ids of messages, and the texts of summaries.
async fn left(messages: Vec<Message>) -> [Vec<String>; 4] {
    let strategies: [Box<dyn CompactionStrategy>; 4] = [
        Box::new(TruncationStrategy::new(3, 2).unwrap()),
        Box::new(SlidingWindowStrategy::new(1).unwrap()),
        Box::new(SelectiveToolCallCompactionStrategy::new(0)),
        Box::new(ToolResultCompactionStrategy::new(0)),
    ];
    let mut left = <[Vec<String>; 4]>::default();
    for (left, strategy) in left.iter_mut().zip(strategies) {
        let mut list = numbered(messages.clone());
        strategy.compact(&mut list).await.unwrap();
        let seen = list
            .visible()
            .map(|message| match message.message_id.as_deref() {
                Some(id) if id.starts_with('m') => id.to_owned(),
                _ => message.text(),
            });
        *left = seen.collect();
    }
    left
}

#[tokio::test]
async fn unknown_roles_are_text_of_the_model() {
    let messages = vec![
        says("developer", vec![Content::text("rule")]),
        Message::user("q"),
        says("critic", vec![Content::text("hm")]),
        calls(&["a"]),
        says("critic", vec![Content::text("hm")]),
        answer("a"),
    ];
    assert_eq!(groups(messages.clone()), [0, 1, 2, 3, 4, 3]);
    let [truncation, window, tool_calls, tool_results] = left(messages).await;
    assert_eq!(truncation, ["m4"]);
    assert_eq!(window, ["m4"]);
    assert_eq!(tool_calls, ["m0", "m1", "m2", "m4"]);
    let short = "[Tool results: look: result of a]";
    assert_eq!(tool_results, ["m0", "m1", "m2", short, "m4"]);
}

#[tokio::test]
async fn messages_without_contents_stay_in_their_place() {
    let messages = vec![
        says("assistant", Vec::new()),
        Message::user("q"),
        Message::tool(Vec::new()),
        calls(&["a"]),
        Message::tool(Vec::new()),
        answer("a"),
    ];
    assert_eq!(groups(messages.clone()), [0, 1, 2, 3, 3, 3]);
    let [truncation, window, tool_calls, tool_results] = left(messages).await;
    assert_eq!(truncation, ["m3", "m4", "m5"]);
    assert_eq!(window, ["m3", "m4", "m5"]);
    assert_eq!(tool_calls, ["m0", "m1"]);
    let short = "[Tool results: look: result of a]";
    assert_eq!(
        tool_results,
        ["m0", "m1", "[Tool results: no results]", short]
    );
}

#[tokio::test]
async fn calls_with_an_empty_id_are_never_linked() {
    let messages = vec![
        calls(&[""]),
        answer(""),
        calls(&[""]),
        Message::user("q"),
        answer(""),
    ];
    assert_eq!(groups(messages.clone()), [0, 0, 2, 3, 4]);
    let [_, _, tool_calls, tool_results] = left(messages).await;
    assert_eq!(tool_calls, ["m3"]);
    let short = "[Tool results: result of]";
    assert_eq!(
        tool_results,
        [short, "[Tool results: no results]", "m3", short]
    );
}

#[tokio::test]
async fn a_result_before_its_call_belongs_to_nothing() {
    let messages = vec![
        Message::user("q"),
        answer("a"),
        calls(&["a"]),
        Message::user("n"),
    ];
    assert_eq!(groups(messages), [0, 1, 2, 3]);
}

#[tokio::test]
async fn reasoning_between_parallel_calls_stays_with_all_of_them() {
    let messages = vec![
        calls(&["a"]),
        thought("t1"),
        calls(&["b"]),
        answer("a"),
        answer("b"),
        thought("t2"),
        thought("t3"),
        calls(&["c"]),
        thought("t4"),
        answer("c"),
    ];
    assert_eq!(groups(messages.clone()), [0, 0, 0, 0, 0, 5, 5, 5, 5, 5]);
    let [truncation, window, tool_calls, _] = left(messages).await;
    assert_eq!(truncation, ["m5", "m6", "m7", "m8", "m9"]);
    assert_eq!(window, truncation);
    assert_eq!(tool_calls, [""; 0]);
}

#[tokio::test]
async fn a_late_result_of_a_parallel_call_goes_with_its_call() {
    let messages = vec![
        Message::user("q"),
        calls(&["a", "b"]),
        answer("a"),
        Message::user("wait"),
        Message::assistant("text"),
        answer("b"),
        Message::user("n"),
    ];
    assert_eq!(groups(messages.clone()), [0, 1, 1, 3, 4, 1, 6]);
    let [truncation, window, tool_calls, tool_results] = left(messages).await;
    assert_eq!(truncation, ["m4", "m6"]);
    assert_eq!(window, ["m6"]);
    assert_eq!(tool_calls, ["m0", "m3", "m4", "m6"]);
    let short = "[Tool results: look: result of a; look: result of b]";
    assert_eq!(tool_results, ["m0", short, "m3", "m4", "m6"]);
}

#[tokio::test]
async fn an_answer_with_reasoning_and_a_question_do_not_join_the_next_call() {
    let both = vec![Content::text("hello"), Content::reasoning("t")];
    let answered = vec![says("assistant", both), calls(&["a"]), answer("a")];
    assert_eq!(groups(answered), [0, 1, 1]);
    let asked = vec![thought("t"), Message::user("q"), calls(&["a"]), answer("a")];
    assert_eq!(groups(asked), [0, 1, 2, 2]);
    let call = Content::function_call("a", "look", "{}");
    let result = Content::function_result("a", "ok");
    let together = says("assistant", vec![call, result]);
    assert_eq!(
        groups(vec![together, Message::user("q"), answer("a")]),
        [0, 1, 2]
    );
}

#[test]
fn a_long_result_is_cut_between_letters() {
    let mut list = numbered(vec![
        calls(&["a"]),
        Message::tool(vec![Content::function_result("a", "é".repeat(5000))]),
        Message::user("n"),
    ]);
    assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
    let text = &texts(&list)[0];
    assert_eq!(text.chars().count(), 4096);
    assert!(text.starts_with("[Tool results: look: éé"));
    assert!(text.ends_with("éé... [truncated]]"));
}

/// The short text of a call of `look` with this result.
fn short_text(result: Content) -> String {
    let mut list = numbered(vec![calls(&["a"]), Message::tool(vec![result])]);
    assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
    texts(&list).remove(0)
}

#[test]
fn values_of_a_result_are_text() {
    for (value, expected) in [
        (json!(""), "[Tool results: look:]"),
        (json!({}), "[Tool results: look: {}]"),
        (json!(0), "[Tool results: look: 0]"),
        (json!(false), "[Tool results: look: false]"),
        (
            json!({"a": null, "b": 1}),
            r#"[Tool results: look: {"a": null, "b": 1}]"#,
        ),
    ] {
        let mut result = Content::function_result("a", "");
        result.as_function_result_mut().unwrap().result = Some(value);
        assert_eq!(short_text(result), expected);
    }
}

#[test]
fn a_result_that_is_not_there_says_so() {
    let mut result = Content::function_result("a", "");
    let inner = result.as_function_result_mut().unwrap();
    (inner.result, inner.items) = (None, None);
    assert_eq!(
        short_text(result.clone()),
        "[Tool results: look: no result]"
    );
    // A store can have only the parts of a result.
    result.as_function_result_mut().unwrap().items = Some(vec![Content::text("sunny")]);
    assert_eq!(short_text(result), "[Tool results: look: sunny]");

    let mut hosted = Content::mcp_result("m", "x");
    if let ContentKind::McpResult(result) = &mut hosted.kind {
        result.output = None;
    }
    let call = Content::mcp_call("m", "server", "find", "{}");
    let mut list = numbered(vec![says("assistant", vec![call, hosted])]);
    assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
    assert_eq!(texts(&list), ["[Tool results: find: no result]"]);
}

#[test]
fn a_computer_call_without_actions_says_so() {
    let mut call = Content::computer_call("i", "c", vec![json!({"type": "click"})]).unwrap();
    if let ContentKind::ComputerCall(call) = &mut call.kind {
        call.actions.clear();
    }
    let line = message_line(1, &says("assistant", vec![call]));
    assert_eq!(
        line,
        "1. [assistant] computer_tool_call: no actions [call_id=c]"
    );
}

#[tokio::test]
async fn nothing_to_compact_is_no_error() {
    for strategy in strict_strategies() {
        let name = strategy.name().to_owned();
        let compaction = Compaction {
            strategy: Some(strategy),
            tokenizer: None,
        };
        let mut run = run_of(Vec::new());
        assert!(model_call(&mut run, &compaction).await.is_empty(), "{name}");
        // All is hidden already, by a person.
        let mut run = run_of(vec![Message::user("a"), calls(&["a"]), answer("a")]);
        for entry in run.entries_mut() {
            entry.marks.exclude("own");
        }
        model_call(&mut run, &compaction).await;
        assert_eq!(hidden(run.entries()), [0, 1, 2], "{name}");
        assert_eq!(run.entries().len(), 3, "{name}");
        let reason = run.entries()[0].marks.exclude_reason.as_deref();
        assert!(reason == Some("own") || name == "HideAll", "{name}");
    }
}

/// Says that each text has the same number of tokens.
struct Always(u64);

impl Tokenizer for Always {
    fn count(&self, _: &str) -> u64 {
        self.0
    }
}

#[tokio::test]
async fn a_strange_tokenizer_does_not_stop_a_run() {
    for tokens in [0, u64::MAX / 2] {
        for strategy in strict_strategies() {
            let tokenizer: Arc<dyn Tokenizer> = Arc::new(Always(tokens));
            let compaction = Compaction {
                strategy: Some(strategy),
                tokenizer: Some(tokenizer),
            };
            let messages = vec![
                Message::user("a"),
                calls(&["a"]),
                answer("a"),
                Message::user("b"),
            ];
            model_call(&mut run_of(messages), &compaction).await;
        }
    }
}
