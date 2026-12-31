//! An agent whose model wants to use a tool that needs a yes.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::{Value, json};

use super::state;
use crate::support::approvals::{Guarded, decide, pending};
use crate::support::models::kept;
use crate::support::{Caller, Reply, contents_of, types};

const NO_MATCH: &str = "The stored approval does not match the current native pending request.";

fn assert_no_questions(messages: &[Value]) {
    for kind in ["function_approval_request", "function_approval_response"] {
        assert!(contents_of(messages, kind).is_empty(), "{kind}");
    }
}

fn counts(reply: &Reply) -> (u64, u64) {
    let usage = &reply.answer()["usage"];
    let count = |name: &str| usage[name].as_u64().unwrap();
    (count("input_tokens"), count("output_tokens"))
}

/// Asks, answers, goes on, and answers again.
async fn assert_one_answer(
    is_stream: bool,
    approved: bool,
    history: HistorySource,
    limit: Option<usize>,
) {
    let guarded = Guarded::counting(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), history);
    let host = match limit {
        Some(limit) => host.most_history_items(limit),
        None => host,
    };
    let caller = Caller::local(host);
    let first = caller.say("Hello", is_stream).await;
    assert_eq!(
        types(&first.output()),
        ["function_call", "mcp_approval_request"]
    );
    assert_eq!(counts(&first), (10, 1));
    assert_eq!(pending(&sessions.get(&first.id()).unwrap()).len(), 1);
    guarded.assert_ran(&[], 1);

    let ran: &[&str] = if approved { &["/safe"] } else { &[] };
    let decision = decide(&first.question(), approved);
    let second = caller
        .reply_to(&first, vec![decision.clone()], is_stream)
        .await;
    let output = second.output();
    assert_eq!(types(&output), ["function_call_output", "message"]);
    assert_eq!(output[0]["call_id"], "provider-call");
    assert_eq!(first.output()[0]["call_id"], "provider-call");
    assert_eq!(counts(&second), (20, 2));
    guarded.assert_ran(ran, 2);
    let last = guarded.last();
    assert_no_questions(&last);
    for kind in ["function_call", "function_result"] {
        let contents = contents_of(&last, kind);
        assert_eq!(contents.len(), 1, "{kind}");
        assert_eq!(contents[0]["call_id"], "provider-call");
    }
    assert!(pending(&sessions.get(&second.id()).unwrap()).is_empty());

    caller.follow("continue", false, &second).await.complete();
    guarded.assert_ran(ran, 3);
    assert_no_questions(&guarded.last());
    let again = caller.reply_to(&second, vec![decision], false).await;
    again.assert_wrong(NO_MATCH);
    guarded.assert_ran(ran, 3);
}

#[tokio::test]
async fn test_native_agent_consumes_serialized_session_approval() {
    for is_stream in [false, true] {
        for approved in [false, true] {
            assert_one_answer(is_stream, approved, HistorySource::Host, Some(1)).await;
        }
    }
}

#[tokio::test]
async fn test_native_approval_usage_preserves_resume_and_history() {
    for is_stream in [false, true] {
        for approved in [false, true] {
            for history in [HistorySource::Host, HistorySource::Agent] {
                assert_one_answer(is_stream, approved, history, None).await;
            }
        }
    }
}

/// The same answer to the first response, after it was used one time. This is a fork, and the tool must not run a second time.
#[tokio::test]
async fn an_answer_counts_one_time_also_for_the_first_response() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    let yes = decide(&first.question(), true);
    caller
        .reply_to(&first, vec![yes.clone()], false)
        .await
        .complete();
    let before = state(&sessions, &first.id());
    let again = caller.reply_to(&first, vec![yes], false).await;
    assert_eq!(again.answer()["status"], "failed");
    guarded.assert_ran(&["/safe"], 2);
    assert_eq!(state(&sessions, &first.id()), before);
}

#[tokio::test]
async fn a_failed_run_does_not_open_the_question_again() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, sessions) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    sessions.fail_save(Some(Error::new(ErrorKind::Storage, "storage unavailable")));
    let yes = decide(&first.question(), true);
    let failed = caller.reply_to(&first, vec![yes.clone()], false).await;
    assert_eq!(failed.answer()["status"], "failed");
    // The host must close the question before the run, and it could not.
    guarded.assert_ran(&[], 1);
    sessions.fail_save(None);
    caller.reply_to(&first, vec![yes], false).await.complete();
    guarded.assert_ran(&["/safe"], 2);
    let used = json!(sessions.saved().len());
    assert!(used.as_u64().unwrap() > 1);
}
