//! A question goes to the caller, and one answer comes back.

mod batches;
mod forged;
mod links;
mod mixed;
mod model;
mod new_input;
mod queued;
mod records;
mod service;
mod stale;
mod waiting;

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost};
use agent_framework_testkit::{Act, agent_update};
use serde_json::{Value, json};

use crate::support::approvals::{
    after, asking, asks, decide, decisions, pending, question, question_with,
};
use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{
    Caller, agent, call, content, contents_of, host, input_of, parse, says, stream, text,
};

/// A session in its saved form. Two equal ones have the same questions, marks and history.
fn state(sessions: &Sessions, id: &str) -> Value {
    json!(sessions.get(id).unwrap())
}

fn parse_if(host: ResponsesHost, with_parser: bool) -> ResponsesHost {
    if with_parser { parse(host) } else { host }
}

/// Changes a saved session.
fn change(sessions: &Sessions, id: &str, change: impl FnOnce(&Session)) {
    let session = sessions.get(id).unwrap();
    change(&session);
    sessions.put(id, &session);
}

#[tokio::test]
async fn test_non_streaming_emits_mcp_approval_request_and_persists_native_session() {
    for history in [HistorySource::Agent, HistorySource::Host] {
        let question = question("apr_test");
        let (host, sessions) = kept(asking(&question), history);
        let reply = Caller::local(host).say("Hello", false).await;
        let item = &reply.output_of("mcp_approval_request")[0];
        assert_eq!(item["name"], "delete_file");
        assert_eq!(item["server_label"], "my_server");
        assert_ne!(item["id"], "apr_test");
        assert!(item.get("internal_metadata").is_none());
        let session = sessions.get(&reply.id()).unwrap();
        assert_eq!(pending(&session), [json!(question)]);
    }
}

#[tokio::test]
async fn test_streaming_emits_mcp_approval_request_and_persists_native_session() {
    let before = [
        "Checking the refund policy.",
        "The refund requires approval.",
    ];
    for history in [HistorySource::Agent, HistorySource::Host] {
        for has_words in [false, true] {
            let question = question("apr_streaming");
            let mut updates = Vec::new();
            for (index, words) in before.iter().enumerate().filter(|_| has_words) {
                let id = format!("message_{index}");
                updates.push(agent_update(Some(&id), vec![text(words)]));
            }
            updates.push(agent_update(None, vec![question.clone()]));
            let act = asks(vec![question.clone()], Act::Stream(updates));
            let (host, sessions) = kept(agent(act), history);
            let reply = Caller::local(host).say("Hello", true).await;
            reply.complete();
            reply.question();
            let done = reply.events_of("response.output_text.done");
            let texts: Vec<_> = done.iter().map(|it| it["text"].as_str().unwrap()).collect();
            assert_eq!(texts, if has_words { before.to_vec() } else { vec![] });
            let session = sessions.get(&reply.id()).unwrap();
            assert_eq!(pending(&session), [json!(question)]);
        }
    }
}

#[tokio::test]
async fn test_round_trip_approval_response_reaches_agent() {
    for is_stream in [false, true] {
        let agent = asking(&question("apr_test")).then(after(vec![text("done")]));
        let caller = Caller::local(parse(host(&agent)));
        let first = caller.say("Hello", false).await;
        let yes = decide(&first.question(), true);
        caller
            .reply_to(&first, vec![yes], is_stream)
            .await
            .complete();
        let input = input_of(&agent, 1);
        assert_eq!(decisions(&input), [("apr_test".to_owned(), true)]);
        let answers = contents_of(&input, "function_approval_response");
        assert_eq!(answers[0]["function_call"]["name"], "delete_file");
    }
}

#[tokio::test]
async fn test_round_trip_approval_response_rejected() {
    let agent = asking(&question("apr_test")).then(after(vec![text("ok")]));
    let caller = Caller::local(host(&agent));
    let first = caller.say("Hello", false).await;
    let no = decide(&first.question(), false);
    caller.reply_to(&first, vec![no], false).await.complete();
    assert_eq!(
        decisions(&input_of(&agent, 1)),
        [("apr_test".to_owned(), false)]
    );
}

#[tokio::test]
async fn test_approval_response_referencing_unknown_id_fails() {
    for with_parser in [false, true] {
        let agent = says("ok");
        let caller = Caller::local(parse_if(host(&agent), with_parser));
        let reply = caller
            .items(vec![decide("apr_unknown", true)], false, json!({}))
            .await;
        reply.assert_failed("apr_unknown");
        assert!(agent.requests().is_empty());
    }
}

#[tokio::test]
async fn test_deferred_approval_preserves_streamed_output_order() {
    let question = question("apr_test");
    let act = stream(vec![
        vec![text("before")],
        vec![question.clone()],
        vec![text("after")],
    ]);
    let agent = agent(asks(vec![question], act));
    let reply = Caller::local(host(&agent)).say("Hello", true).await;
    reply.complete();
    let order: Vec<String> = reply
        .events()
        .iter()
        .filter_map(|event| match event["type"].as_str().unwrap() {
            "response.output_text.done" => event["text"].as_str().map(str::to_owned),
            "response.output_item.added" if event["item"]["type"] == "mcp_approval_request" => {
                Some("approval".to_owned())
            }
            _ => None,
        })
        .collect();
    assert_eq!(order, ["before", "approval", "after"]);
}

#[tokio::test]
async fn test_custom_agent_cannot_publish_approval_without_matching_native_state() {
    let asked = question("apr_test");
    let other = question_with("apr_test", "call_1", &json!("{\"path\": \"/different\"}"));
    for is_stream in [false, true] {
        for recorded in [vec![], vec![other.clone()]] {
            let act = asks(recorded.clone(), stream(vec![vec![asked.clone()]]));
            let (host, sessions) = kept(agent(act), HistorySource::Agent);
            let reply = Caller::local(host).say("Hello", is_stream).await;
            reply.assert_failed("matching native pending");
            assert!(reply.questions().is_empty());
            let session = sessions.get(&reply.id()).unwrap();
            assert_eq!(
                pending(&session),
                recorded.iter().map(|it| json!(it)).collect::<Vec<_>>()
            );
        }
    }
}

#[tokio::test]
async fn test_session_save_failure_does_not_publish_resumable_approval() {
    for is_stream in [false, true] {
        let (host, sessions) = kept(asking(&question("apr_test")), HistorySource::Host);
        sessions.fail_save(Some(Error::new(ErrorKind::Storage, "storage unavailable")));
        let reply = Caller::local(host).say("Hello", is_stream).await;
        assert_eq!(reply.answer()["status"], "failed");
        assert!(reply.questions().is_empty());
        assert!(!reply.body.contains("storage unavailable"));
    }
}

#[tokio::test]
async fn test_agent_request_for_a_caller_run_tool_needs_parse_input() {
    let search = call("call_1", "search", json!("{\"q\": \"hello\"}"));
    let mut request =
        content(json!({"type": "function_call", "call_id": "call_1", "name": "search"}));
    request.user_input_request = true;
    let computer = content(json!({
        "type": "computer_tool_call", "id": format!("cu_{}", "a".repeat(48)), "call_id": "call_1", "actions": [{"type": "click", "x": 10, "y": 20}],
        "user_input_request": true,
    }));
    for updates in [vec![vec![search], vec![request]], vec![vec![computer]]] {
        for is_stream in [false, true] {
            for with_parser in [false, true] {
                let agent = agent(stream(updates.clone()));
                let caller = Caller::local(parse_if(host(&agent), with_parser));
                let reply = caller.say("Hello", is_stream).await;
                if with_parser {
                    reply.complete();
                    continue;
                }
                assert_eq!(reply.failure().0, "server_error");
                reply.assert_failed("Supply parse_input to ResponsesHostServer");
            }
        }
    }
}
