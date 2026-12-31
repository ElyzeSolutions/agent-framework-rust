//! Two questions at one time. The caller answers both together.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, keys};
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesRequest};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{change, parse_if, state};
use crate::support::approvals::{By, Guarded, asks, decide, pending, question, question_with};
use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reply, agent, consent, contents_of, host_of, stream, text};

const PATHS: [&str; 2] = ["/safe", "/other"];
const WHOLE: &str = "complete pending approval request batch";

/// The arguments of each question.
pub(super) fn paths(reply: &Reply) -> Vec<String> {
    let items = reply.output_of("mcp_approval_request").into_iter();
    let path = |item: Value| -> String {
        let arguments: Value = serde_json::from_str(item["arguments"].as_str().unwrap()).unwrap();
        arguments["path"].as_str().unwrap().to_owned()
    };
    items.map(path).collect()
}

fn call_ids(messages: &[Value], kind: &str) -> Vec<Value> {
    let contents = contents_of(messages, kind).into_iter();
    contents.map(|it| it["call_id"].clone()).collect()
}

#[tokio::test]
async fn test_native_approval_batch_rejects_partial_then_accepts_complete() {
    for is_stream in [false, true] {
        for is_first in [false, true] {
            for with_parser in [false, true] {
                for by in By::ALL {
                    let guarded = Guarded::new(&PATHS);
                    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
                    let caller = Caller::local(parse_if(host.most_history_items(1), with_parser));
                    let first = caller.say_with("Hello", is_stream, by.start()).await;
                    assert_eq!(paths(&first), PATHS);
                    let ids = first.questions();
                    let before = state(&sessions, &by.session(&first));
                    let both = vec![decide(&ids[0], is_first), decide(&ids[1], !is_first)];
                    let one = both[..1].to_vec();
                    let partial = caller.items(one, is_stream, by.next(&first)).await;
                    partial.assert_wrong(WHOLE);
                    guarded.assert_ran(&[], 1);
                    assert_eq!(state(&sessions, &by.session(&first)), before);
                    caller
                        .items(both, is_stream, by.next(&first))
                        .await
                        .complete();
                    guarded.assert_ran(&PATHS[usize::from(!is_first)..][..1], 2);
                    let last = guarded.last();
                    let expected = ["provider-call", "provider-call-1"];
                    assert_eq!(call_ids(&last, "function_call"), expected);
                    assert_eq!(call_ids(&last, "function_result"), expected);
                }
            }
        }
    }
}

#[tokio::test]
async fn test_invalid_approval_batch_does_not_resolve_agent_factory() {
    for is_stream in [false, true] {
        let guarded = Guarded::new(&PATHS);
        let made = Arc::new(AtomicUsize::new(0));
        let (agent, count) = (guarded.agent.clone(), Arc::clone(&made));
        let source = AgentSource::from_factory(move |_: Arc<ResponsesRequest>| {
            // The second agent needs a consent, so a check after it would give another failure.
            let error = (count.fetch_add(1, Ordering::SeqCst) > 1).then(consent);
            let agent = agent.clone();
            async move { error.map_or(Ok(agent), Err) }
        });
        let sessions = Sessions::default();
        let host = host_of(source).sessions(Arc::new(sessions.clone()));
        let caller = Caller::local(host);
        let first = caller.say("Hello", false).await;
        let ids = first.questions();
        let before = state(&sessions, &first.id());
        let both = vec![decide(&ids[0], true), decide(&ids[1], false)];
        let partial = caller.reply_to(&first, both[..1].to_vec(), is_stream).await;
        partial.assert_wrong(WHOLE);
        assert_eq!(made.load(Ordering::SeqCst), 1);
        guarded.assert_ran(&[], 1);
        assert_eq!(state(&sessions, &first.id()), before);
        caller.reply_to(&first, both, is_stream).await.complete();
        assert_eq!(made.load(Ordering::SeqCst), 2);
        guarded.assert_ran(&["/safe"], 2);
    }
}

#[tokio::test]
async fn test_invalid_approval_ids_leave_batch_unchanged() {
    for is_stream in [false, true] {
        for is_double in [false, true] {
            let guarded = Guarded::new(&PATHS);
            let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
            let caller = Caller::local(host);
            let first = caller.say("Hello", false).await;
            let ids = first.questions();
            let before = state(&sessions, &first.id());
            let (other, text) = if is_double {
                (ids[0].as_str(), "Duplicate approval replies")
            } else {
                ("mcpr_unknown", "mcpr_unknown")
            };
            let wrong = vec![decide(&ids[0], true), decide(other, false)];
            caller
                .reply_to(&first, wrong, is_stream)
                .await
                .assert_wrong(text);
            guarded.assert_ran(&[], 1);
            assert_eq!(state(&sessions, &first.id()), before);
            let both = vec![decide(&ids[0], true), decide(&ids[1], false)];
            caller.reply_to(&first, both, is_stream).await.complete();
            guarded.assert_ran(&["/safe"], 2);
        }
    }
}

/// Another host took the first answer already, and the run waits for the rest.
fn stage_first(session: &Session) {
    let mut record: Value = session.get(keys::APPROVALS).unwrap().unwrap();
    let requests = record["pending_approval_requests"]
        .as_array()
        .unwrap()
        .clone();
    let ids: Vec<Value> = requests.iter().map(|it| it["id"].clone()).collect();
    let answer = json!({
        "type": "function_approval_response", "id": ids[0], "approved": true,
        "function_call": requests[0]["function_call"],
        "additional_properties": {"_approval_request_id": ids[0]},
    });
    record["already_approved_approval_request_groups"] =
        json!([{"approval_request_ids": ids, "approval_responses": [answer]}]);
    session.set(keys::APPROVALS, record);
}

#[tokio::test]
async fn test_approval_batch_accepts_only_decisions_not_already_staged() {
    let guarded = Guarded::new(&PATHS);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    change(&sessions, &first.id(), stage_first);
    let no = decide(&first.questions()[1], false);
    caller.reply_to(&first, vec![no], false).await.complete();
    guarded.assert_ran(&["/safe"], 2);
}

fn other_question() -> Content {
    question_with("other", "other-call", &json!("{\"path\": \"/foo\"}"))
}

#[tokio::test]
async fn test_custom_agent_must_emit_the_complete_pending_approval_batch() {
    for is_stream in [false, true] {
        let asked = question("deferred-approval");
        let both = vec![asked.clone(), other_question()];
        let updates = stream(vec![vec![asked], vec![text("after approval")]]);
        let agent = agent(asks(both.clone(), updates));
        let (host, sessions) = kept(agent.clone(), HistorySource::Agent);
        let reply = Caller::local(host).say("Hello", is_stream).await;
        reply.assert_failed("must emit every unqueued pending approval request");
        assert!(reply.questions().is_empty());
        assert_eq!(agent.open_runs(), 0);
        let session = sessions.get(&reply.id()).unwrap();
        assert_eq!(pending(&session).len(), both.len());
        assert!(
            !state(&sessions, &reply.id())
                .to_string()
                .contains("_foundry_approval_occurrence")
        );
    }
}
