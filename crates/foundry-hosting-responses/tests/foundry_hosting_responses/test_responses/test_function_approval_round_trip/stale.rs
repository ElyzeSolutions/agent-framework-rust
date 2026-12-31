//! An old answer never fits a new question, also when the agent uses its id again.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{Session, keys};
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::{Value, json};

use super::{change, parse_if, state};
use crate::support::approvals::{
    after, asking, asks, decide, decisions, pending, question, question_with,
};
use crate::support::models::kept;
use crate::support::stores::Faulty;
use crate::support::{Caller, answers, ask_in, content, contents_of, input_of, stream, text};

const NO_MATCH: &str = "does not match the current native pending request";

/// A question of the agent with other arguments, another tool or another server.
fn question_of(arguments: &str, change: &Value) -> Content {
    let mut question = json!(question_with("apr_test", "call_1", &json!(arguments)));
    for (name, value) in change.as_object().unwrap() {
        question["function_call"][name] = value.clone();
    }
    content(question)
}

/// Asks with these questions in the saved session, and keeps the mark of the host.
fn replace(session: &Session, question: &Content) {
    let saved: Value = session.get(keys::APPROVALS).unwrap().unwrap();
    let marks = &saved["pending_approval_requests"][0]["additional_properties"];
    let mut question = json!(question);
    question["additional_properties"] = marks.clone();
    ask_in(session, &[content(question)]);
}

#[tokio::test]
async fn test_stale_wire_approval_cannot_bind_to_reused_native_id() {
    let cases = [
        ("{}", json!({"name": "another_tool"})),
        (
            "{}",
            json!({
                "server_name": "another_server",
                "additional_properties": {"server_label": "another_server"},
            }),
        ),
        (
            "{\"path\": \"/safe\"}",
            json!({"arguments": "{\"path\": \"/other\"}"}),
        ),
        ("{\"value\": true}", json!({"arguments": "{\"value\": 1}"})),
        ("{\"value\": 1}", json!({"arguments": "{\"value\": true}"})),
        (
            "{\"value\": 1.00000000000000000001}",
            json!({"arguments": "{\"value\": 1.00000000000000000002}"}),
        ),
        ("opaque", json!({"arguments": "different"})),
    ];
    for (index, (arguments, difference)) in cases.into_iter().enumerate() {
        for history in [HistorySource::Host, HistorySource::Agent] {
            let (is_stream, with_parser) = (index % 2 == 0, index % 3 == 0);
            let agent = asking(&question_of(arguments, &json!({})));
            let (host, sessions) = kept(agent.clone(), history);
            let caller = Caller::local(parse_if(host, with_parser));
            let first = caller.say("Hello", is_stream).await;
            let new = question_of(arguments, &difference);
            change(&sessions, &first.id(), |session| replace(session, &new));
            let yes = decide(&first.question(), true);
            let reply = caller.reply_to(&first, vec![yes], is_stream).await;
            reply.assert_wrong(NO_MATCH);
            assert_eq!(agent.requests().len(), 1);
            let session = sessions.get(&first.id()).unwrap();
            assert_eq!(pending(&session), [json!(new)]);
        }
    }
}

#[tokio::test]
async fn test_stale_wire_approval_cannot_match_identical_new_occurrence() {
    for is_stream in [false, true] {
        for with_parser in [false, true] {
            for has_id in [false, true] {
                let mut asked = json!(question("apr_test"));
                if has_id {
                    asked["function_call"]["id"] = json!("reused-provider-item-id");
                }
                let asked = content(asked);
                let again = asks(vec![asked.clone()], stream(vec![vec![asked.clone()]]));
                let agent = asking(&asked).then(again).then(after(vec![text("done")]));
                let (host, sessions) = kept(agent.clone(), HistorySource::Host);
                let caller = Caller::local(parse_if(host, with_parser));
                let first = caller.say("Hello", false).await;
                let second = caller.follow("new occurrence", false, &first).await;
                assert_ne!(first.question(), second.question());
                let before = state(&sessions, &second.id());
                let old = decide(&first.question(), true);
                let stale = caller.reply_to(&second, vec![old], is_stream).await;
                stale.assert_wrong(NO_MATCH);
                assert_eq!(state(&sessions, &second.id()), before);
                assert_eq!(agent.requests().len(), 2);
                let yes = decide(&second.question(), true);
                caller
                    .reply_to(&second, vec![yes], is_stream)
                    .await
                    .complete();
                assert_eq!(agent.requests().len(), 3);
            }
        }
    }
}

#[tokio::test]
async fn test_wire_approval_accepts_equivalent_argument_serialization() {
    let cases = [
        (
            "{\"a\": 1, \"b\": [true, null]}",
            json!({"b": [true, null], "a": 1}),
        ),
        (
            "{\"value\": 1.0, \"name\": \"\\u4e2d\"}",
            json!("{\"name\": \"\u{4e2d}\", \"value\": 1e0}"),
        ),
        ("opaque", json!("opaque")),
    ];
    for (arguments, restored) in cases {
        for is_stream in [false, true] {
            let first = question_of(arguments, &json!({}));
            let agent = asking(&first).then(after(vec![text("done")]));
            let (host, sessions) = kept(agent.clone(), HistorySource::Host);
            let caller = Caller::local(host);
            let first = caller.say("Hello", false).await;
            let same = question_of(arguments, &json!({"arguments": restored}));
            change(&sessions, &first.id(), |session| replace(session, &same));
            let yes = decide(&first.question(), true);
            caller
                .reply_to(&first, vec![yes], is_stream)
                .await
                .complete();
            let input = input_of(&agent, 1);
            assert_eq!(decisions(&input).len(), 1);
            let answer = &contents_of(&input, "function_approval_response")[0];
            assert_eq!(answer["function_call"]["arguments"], restored);
        }
    }
}

#[tokio::test]
async fn test_wire_correlation_cannot_cross_native_sessions() {
    for is_stream in [false, true] {
        let agent = asking(&question("apr_test"));
        let (host, sessions) = kept(agent.clone(), HistorySource::Host);
        let caller = Caller::local(host);
        let first = caller.say("Hello", false).await;
        let other = caller.say("Hello", false).await;
        let yes = decide(&first.question(), true);
        let reply = caller.reply_to(&other, vec![yes], is_stream).await;
        reply.assert_wrong("The approval does not belong to this native session.");
        assert_eq!(agent.requests().len(), 2);
        let session = sessions.get(&other.id()).unwrap();
        assert_eq!(pending(&session).len(), 1);
    }
}

#[tokio::test]
async fn test_legacy_wire_approval_requires_new_conversation() {
    for is_stream in [false, true] {
        let agent = asking(&question("apr_test"));
        let (host, sessions) = kept(agent.clone(), HistorySource::Host);
        // An earlier version kept only the id of the agent.
        let store = Faulty::changes_items(answers(), |item| {
            let notes = item.get_mut("internal_metadata").unwrap();
            notes["agent_framework_approval_id"] = json!("apr_test");
        });
        let caller = Caller::local(host.responses(Arc::new(store)));
        let first = caller.say("Hello", false).await;
        let before = state(&sessions, &first.id());
        let yes = decide(&first.question(), true);
        let reply = caller.reply_to(&first, vec![yes], is_stream).await;
        reply.assert_wrong("unsupported stored format; start a new conversation");
        assert_eq!(state(&sessions, &first.id()), before);
        assert_eq!(agent.requests().len(), 1);
    }
}
