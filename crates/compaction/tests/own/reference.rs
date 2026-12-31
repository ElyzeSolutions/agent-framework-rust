//! Compares groups, token counts and strategies with Python. `reference/make.py` writes the file with the answers of Python.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_compaction::{
    ContextWindowCompactionStrategy, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    TokenBudgetComposedStrategy, ToolResultCompactionStrategy, TruncationStrategy, annotate,
};
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{CharacterEstimate, GroupKind, MessageList};
use agent_framework_core::types::{Content, Message, Role};
use serde::Deserialize;
use serde_json::json;

/// A conversation, and what Python does with it.
#[derive(Deserialize)]
struct Case {
    /// The kind of each message, and the ids of its calls or results.
    messages: Vec<Vec<String>>,
    groups: Vec<String>,
    kinds: Vec<GroupKind>,
    tokens: Vec<u64>,
    /// For each strategy whether it changed something, and what the model sees: an id, or the text of a summary.
    visible: BTreeMap<String, (bool, Vec<String>)>,
}

fn message(number: usize, code: &[String]) -> Message {
    let [kind, ids @ ..] = code else {
        panic!("a message has a kind")
    };
    let each = |make: fn(&str) -> Content| ids.iter().map(|id| make(id)).collect::<Vec<_>>();
    let model = |contents| Message::new(Role::ASSISTANT, contents);
    let message = match kind.as_str() {
        "user" => Message::user(format!("question {number}")),
        "system" => Message::system(format!("rule {number}")),
        "text" => Message::assistant(format!("answer {number} é")),
        "think" => model(vec![Content::reasoning(format!("thought {number}"))]),
        "call" => model(each(|id| Content::function_call(id, "look", r#"{"a":1}"#))),
        "search" => model(each(|id| {
            Content::search_call(id, "find", json!({"q": "x"}).as_object().cloned().unwrap())
        })),
        "found" => model(each(|id| {
            Content::search_result(id, "find", format!("found {id}"))
        })),
        "result" => Message::tool(each(|id| {
            Content::function_result(id, format!("result of {id}"))
        })),
        other => panic!("{other} is no kind"),
    };
    Message {
        message_id: Some(format!("m{number}")),
        ..message
    }
}

fn strategy(name: &str) -> Box<dyn CompactionStrategy> {
    let tokens = || Arc::new(CharacterEstimate);
    match name {
        "truncation" => Box::new(TruncationStrategy::new(8, 4).unwrap()),
        "truncation_tokens" => {
            let strategy = TruncationStrategy::new(250, 120)
                .unwrap()
                .preserve_system(false);
            Box::new(strategy.with_tokenizer(tokens()))
        }
        "window" => Box::new(SlidingWindowStrategy::new(3).unwrap()),
        "tool_calls" => Box::new(SelectiveToolCallCompactionStrategy::new(1)),
        "tool_results" => Box::new(ToolResultCompactionStrategy::new(1)),
        "budget" => {
            let tools = Arc::new(ToolResultCompactionStrategy::new(0));
            Box::new(TokenBudgetComposedStrategy::new(150, tokens(), vec![tools]))
        }
        "context_window" => {
            let strategy = ContextWindowCompactionStrategy::new(400, 100).unwrap();
            Box::new(strategy.keep_last_tool_call_groups(1))
        }
        other => panic!("{other} is no strategy"),
    }
}

#[tokio::test]
async fn groups_and_strategies_decide_as_python_does() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("reference/python.json")).unwrap();
    assert!(cases.len() >= 50);
    for case in cases {
        let messages = case.messages.iter().enumerate();
        let messages: Vec<_> = messages
            .map(|(number, code)| message(number, code))
            .collect();
        let mut list = MessageList::from(messages.clone());
        annotate(&mut list, Some(&CharacterEstimate));
        let marks = || {
            list.entries()
                .iter()
                .map(|entry| entry.marks.group.as_ref().unwrap())
        };
        assert!(
            marks().map(|mark| &mark.id).eq(&case.groups),
            "{:?}",
            case.messages
        );
        assert!(
            marks().map(|mark| mark.kind).eq(case.kinds.iter().copied()),
            "{:?}",
            case.messages
        );
        assert!(
            marks()
                .filter_map(|mark| mark.token_count)
                .eq(case.tokens.iter().copied()),
            "{:?}",
            case.messages
        );

        for (name, (changed, visible)) in case.visible {
            let mut list = MessageList::from(messages.clone());
            assert_eq!(
                strategy(&name).compact(&mut list).await.unwrap(),
                changed,
                "{name}: {:?}",
                case.messages
            );
            let seen: Vec<_> = list
                .visible()
                .map(|message| {
                    let id = message.message_id.clone().unwrap();
                    if id.starts_with('m') {
                        id
                    } else {
                        message.text()
                    }
                })
                .collect();
            assert_eq!(seen, visible, "{name}: {:?}", case.messages);
        }
    }
}
