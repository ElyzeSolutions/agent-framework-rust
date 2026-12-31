//! An answer to a question comes alone.

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::ParsedAgentRequest;
use agent_framework_foundry_hosting_responses::{HistorySource, InputFilter, ResponsesHost};
use serde_json::{Value, json};

use super::{parse_if, state};
use crate::support::approvals::{By, Guarded, TALK, decide};
use crate::support::models::{chat, kept, recording};
use crate::support::{Caller, contents_of, user};

const MIXED: &str = "cannot be mixed with new input";

/// Where the other words come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    Caller,
    CallerWithoutType,
    Parser,
    CallerWithParser,
}

/// A parser that adds words to an answer that has a field `metadata`.
fn adding(host: ResponsesHost) -> ResponsesHost {
    host.parse_input(|request| async move {
        let mut messages = request.input_messages(&InputFilter::default())?;
        if request.raw_request.contains_key("metadata") {
            messages.push(Message::user("extra parsed input"));
        }
        Ok(ParsedAgentRequest::new(messages))
    })
}

async fn assert_alone(words: Words, is_stream: bool, by: By, limit: Option<usize>) {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let host = match limit {
        Some(limit) => host.most_history_items(limit),
        None => host,
    };
    let caller = Caller::local(match words {
        Words::Parser => adding(host),
        words => parse_if(host, words == Words::CallerWithParser),
    });
    let first = caller.say_with("Hello", false, by.start()).await;
    let before = state(&sessions, &by.session(&first));
    let yes = decide(&first.question(), true);
    let mut items = vec![yes.clone()];
    let mut more = by.next(&first);
    match words {
        Words::Caller | Words::CallerWithParser => items.push(user(json!("extra user input"))),
        Words::CallerWithoutType => {
            items.push(json!({"role": "user", "content": "extra user input"}));
        }
        Words::Parser => more["metadata"] = json!({"add": "words"}),
    }
    let reply = caller.items(items, is_stream, more).await;
    reply.assert_wrong(MIXED);
    guarded.assert_ran(&[], 1);
    assert_eq!(state(&sessions, &by.session(&first)), before);
    let retry = caller.items(vec![yes], is_stream, by.next(&first)).await;
    retry.complete();
    guarded.assert_ran(&["/safe"], 2);
    if by == By::Talk {
        caller
            .follow("forked turn", is_stream, &retry)
            .await
            .complete();
        let once = json!({"previous_response_id": retry.id(), "store": false});
        caller
            .say_with("unstored fork", is_stream, once)
            .await
            .complete();
        caller
            .say_with("later turn", is_stream, by.start())
            .await
            .complete();
        guarded.assert_ran(&["/safe"], 5);
    }
    assert!(!guarded.heard("extra"));
}

#[tokio::test]
async fn test_approval_reply_cannot_include_new_user_input() {
    let all = [
        Words::Caller,
        Words::CallerWithoutType,
        Words::Parser,
        Words::CallerWithParser,
    ];
    for words in all {
        for is_stream in [false, true] {
            for by in By::ALL {
                for limit in [None, Some(3)] {
                    assert_alone(words, is_stream, by, limit).await;
                }
            }
        }
    }
}

#[tokio::test]
async fn test_rejected_approval_input_is_not_replayed_by_unstored_turn() {
    for is_stream in [false, true] {
        for with_parser in [false, true] {
            let guarded = Guarded::new(&["/safe"]);
            let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
            let caller = Caller::local(parse_if(host, with_parser));
            let in_talk = || By::Talk.start();
            let first = caller.say_with("Hello", false, in_talk()).await;
            let before = state(&sessions, TALK);
            let yes = decide(&first.question(), true);
            let mixed = vec![yes.clone(), user(json!("rejected input"))];
            caller
                .items(mixed, is_stream, in_talk())
                .await
                .assert_wrong(MIXED);
            guarded.assert_ran(&[], 1);
            let once = json!({"conversation": TALK, "store": false});
            caller
                .say_with("fresh input", is_stream, once)
                .await
                .complete();
            guarded.assert_ran(&[], 2);
            assert_eq!(state(&sessions, TALK), before);
            caller
                .items(vec![yes], is_stream, in_talk())
                .await
                .complete();
            guarded.assert_ran(&["/safe"], 3);
            assert!(!guarded.heard("rejected input"));
        }
    }
}

#[tokio::test]
async fn test_unknown_approval_input_is_not_replayed_without_pending_approvals() {
    for is_stream in [false, true] {
        for exists in [false, true] {
            for is_stored in [false, true] {
                let client = recording();
                let agent = chat(&client).build().unwrap();
                let (host, _) = kept(agent, HistorySource::Host);
                let caller = Caller::local(host);
                if exists {
                    caller
                        .say_with("Hello", false, By::Talk.start())
                        .await
                        .complete();
                }
                let mixed = vec![decide("unknown", true), user(json!("rejected input"))];
                let refused = caller.items(mixed, is_stream, By::Talk.start()).await;
                refused.assert_wrong(MIXED);
                let more = json!({"conversation": TALK, "store": is_stored});
                caller
                    .say_with("fresh input", is_stream, more)
                    .await
                    .complete();
                let request = client.requests().pop().unwrap();
                let messages: Vec<Value> = request.messages.visible().map(|it| json!(it)).collect();
                let texts = contents_of(&messages, "text");
                assert!(texts.iter().all(|it| it["text"] != "rejected input"));
            }
        }
    }
}
