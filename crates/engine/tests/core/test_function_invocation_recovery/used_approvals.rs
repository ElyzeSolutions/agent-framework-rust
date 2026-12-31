//! A decision counts one time. After it, the call has a result in each case: also when the model failed, or when no tool may run.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Session, ToolChoice, keys};
use agent_framework_testkit::{
    BROKE_OUT, FakeClient, Fault, Logs, Requests, StrictPairs, TestAgent, contents, describe,
    recorded_results, saved_history, say,
};
use serde_json::json;

use super::{
    REJECTED, assert_failed, assert_settles, call_with_id, calls, decide, gives, on, on_service,
    real, result_ids, storing,
};

const KEPT: &str = "retained for retry";
const GONE: &str = "no pending approval request remains for it";

/// The parts without the ones about approvals, as a service sees them.
fn for_service(parts: Vec<String>) -> Vec<String> {
    let mut parts = parts;
    parts.retain(|part| !part.contains("approval"));
    parts
}

#[tokio::test]
async fn test_approved_replay_keeps_result_through_model_failure() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "guarded"), say("final")]);
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&guarded))
            .chat(Fault::at([2]))
            .chat(StrictPairs)
            .chat(requests.clone());
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let approval = decide(&paused, true);
        let failed = agent.run(&session, [approval.clone()], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(guarded.call_count(), 1);
        assert_eq!(recorded_results(&session), [real("c1", "guarded-result")]);

        let logs = Logs::start();
        let retry = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(guarded.call_count(), 1);
        let sent = [
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(describe(requests.last().messages.visible()), sent);
        let warnings = logs.warnings().join("\n");
        assert!(!warnings.contains("Ignored an approval response"));
        let history = [
            "user:text:go",
            "assistant:function_call:c1",
            "assistant:function_approval_request:c1",
            "user:function_approval_response:c1",
            "tool:function_result:c1",
            "assistant:text:final",
        ];
        assert_eq!(describe(&saved_history(&session)), history);
    }
}

#[tokio::test]
async fn test_retry_of_an_approved_resume_after_a_settled_failure_runs_the_tool_once() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([
            on("resp_1", calls("c1", "guarded")),
            on("resp_2", say("settled")),
            on("resp_3", say("done")),
        ]));
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let (agent, requests, session) = on_service(&client, std::slice::from_ref(&guarded));
        let agent = agent.chat(Fault::at([2]));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let resume = [decide(&paused, true), Message::user("please be brief")];
        let failed = agent.run(&session, resume.clone(), is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(guarded.call_count(), 1);
        let settlement = requests.last();
        let sent = describe(settlement.messages.visible());
        assert_eq!(sent, ["tool:function_result:c1"]);
        assert_settles(&settlement, "resp_1", &["c1"]);
        assert_eq!(session.service_id(), Some("resp_2".into()));

        let retry = agent.run(&session, resume, is_streamed).await;
        assert_eq!(retry.response().text(), "done");
        assert_eq!(guarded.call_count(), 1);
        let last = requests.last();
        assert_eq!(last.options.conversation_id.as_deref(), Some("resp_2"));
        let sent = describe(last.messages.visible());
        assert_eq!(sent, ["user:text:please be brief"]);
        assert_eq!(session.service_id(), Some("resp_3".into()));
    }
}

#[tokio::test]
async fn test_retry_keeps_text_from_the_approval_turn_behind_the_tool_result() {
    for (is_streamed, is_apart) in [(false, false), (false, true), (true, false), (true, true)] {
        let client = FakeClient::new([calls("c1", "guarded"), say("final")]);
        let guarded = gives("guarded", "guarded-result").needs_approval();
        let requests = Requests::new();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&guarded))
            .chat(Fault::at([2]))
            .chat(requests.clone())
            .chat(StrictPairs);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let mut approval = decide(&paused, true);
        let resume = if is_apart {
            vec![approval, Message::user("thanks, continue")]
        } else {
            approval.contents.push(Content::text("thanks, continue"));
            vec![approval]
        };
        let failed = agent.run(&session, resume.clone(), is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(guarded.call_count(), 1);

        let retry = agent.run(&session, resume, is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(guarded.call_count(), 1);
        let mut expected = vec![
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:thanks, continue",
        ];
        let sent = for_service(describe(requests.last().messages.visible()));
        assert_eq!(sent, expected);
        expected.push("assistant:text:final");
        assert_eq!(for_service(describe(&saved_history(&session))), expected);
    }
}

#[tokio::test]
async fn test_replayed_approval_of_an_answered_request_warns_that_nothing_is_pending() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "guarded"), say("done"), say("again")]);
        let guarded = gives("guarded", "ok").needs_approval();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&guarded));
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let approval = decide(&paused, true);
        let done = agent.run(&session, [approval.clone()], is_streamed).await;
        done.end.unwrap();
        let logs = Logs::start();
        let again = agent.run(&session, [approval], is_streamed).await;
        again.end.unwrap();
        assert_eq!(guarded.call_count(), 1);
        let warnings = logs.warnings().join("\n");
        assert!(warnings.contains(GONE), "{warnings}");
        assert!(!warnings.contains(KEPT), "{warnings}");
    }
}

#[tokio::test]
async fn test_approval_response_with_another_occurrence_identity_keeps_the_pending_request() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "guarded"), say("ignored"), say("done")]);
        let guarded = gives("guarded", "ok").needs_approval();
        let agent = TestAgent::new(&client, std::slice::from_ref(&guarded));
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let requests = contents(&paused.response().messages).into_iter();
        let request = requests.filter(|content| content.as_approval_request().is_some());
        let request = request.last().unwrap();
        let id = &request.as_approval_request().unwrap().id;
        let other = call_with_id("c1", "guarded", "another-occurrence");
        let other = Content::approval_request(id.clone(), other);
        let wrong = Message::new(Role::USER, vec![other.to_approval_response(true).unwrap()]);

        let logs = Logs::start();
        let ignored = agent.run(&session, [wrong], is_streamed).await;
        ignored.end.unwrap();
        assert_eq!(guarded.call_count(), 0);
        let warnings = logs.warnings().join("\n");
        assert!(warnings.contains(KEPT), "{warnings}");
        assert!(!warnings.contains(GONE), "{warnings}");

        let done = agent
            .run(&session, [decide(&paused, true)], is_streamed)
            .await;
        done.end.unwrap();
        assert_eq!(guarded.call_count(), 1);
    }
}

#[tokio::test]
async fn test_approved_resume_without_tools_answers_the_call_with_an_error_result() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "guarded"), say("plain"), say("final")]);
        let guarded = gives("guarded", "ok").needs_approval();
        let agent =
            TestAgent::with_history(&client, std::slice::from_ref(&guarded)).chat(StrictPairs);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let approval = decide(&paused, true);
        let mut without_tools = agent.clone();
        without_tools.options.tool_choice = Some(ToolChoice::NONE);
        let resume = without_tools.run(&session, [approval.clone()], is_streamed);
        let played = resume.await;
        assert_eq!(guarded.call_count(), 0);
        let history = describe(&saved_history(&session));
        let end = [
            "tool:function_result:c1".to_owned(),
            format!("assistant:text:{BROKE_OUT}"),
        ];
        assert!(history.ends_with(&end), "{history:?}");
        // The kind of the error is for the program. It is not in the JSON of a history.
        let parts = contents(&played.response().messages).into_iter();
        let result = parts.filter_map(Content::as_function_result).next();
        let exception = result.unwrap().exception.as_deref();
        assert_eq!(exception, Some("FunctionInvocationLimit"));

        let retry = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(retry.response().text(), "final");
        assert_eq!(guarded.call_count(), 0);
    }
}

#[tokio::test]
async fn test_approved_resume_without_tools_resolves_the_call_the_service_holds() {
    for is_streamed in [false, true] {
        let client = storing(FakeClient::new([on("resp_1", calls("c1", "guarded"))]));
        let guarded = gives("guarded", "ok").needs_approval();
        let (mut agent, requests, session) = on_service(&client, std::slice::from_ref(&guarded));
        let paused = agent.run(&session, ["go"], is_streamed).await;
        agent.options.tool_choice = Some(ToolChoice::NONE);
        let resume = agent.run(&session, [decide(&paused, true)], is_streamed);
        resume.await.end.unwrap();
        assert_eq!(guarded.call_count(), 0);
        let last = requests.last();
        assert_eq!(last.options.tool_choice, Some(ToolChoice::NONE));
        assert_eq!(last.options.conversation_id.as_deref(), Some("resp_1"));
        assert_eq!(result_ids(&last), ["c1"]);
    }
}

/// A session in which the request `id` for the call `c1` with the framework id `occ-1` waits.
fn waiting_for(id: &str) -> Session {
    let request = Content::approval_request(id, call_with_id("c1", "guarded", "occ-1"));
    let session = Session::new();
    let record = json!({"pending_approval_requests": [request.to_json()]});
    session.set(keys::APPROVALS, record);
    session
}

/// The warnings of a run whose input has a yes with these ids, and then these messages.
async fn warnings_about(session: &Session, id: &str, call_id: &str, more: Vec<Message>) -> String {
    let logs = Logs::start();
    let request = Content::approval_request(id, super::call(call_id, "guarded"));
    let answer = request.to_approval_response(true).unwrap();
    let mut input = vec![Message::new(Role::USER, vec![answer])];
    input.extend(more);
    let guarded = gives("guarded", "never").needs_approval();
    let client = FakeClient::new([say("done")]);
    let agent = TestAgent::new(&client, std::slice::from_ref(&guarded));
    agent.run(session, input, false).await.end.unwrap();
    assert_eq!(guarded.call_count(), 0);
    logs.warnings().join("\n")
}

#[tokio::test]
async fn test_pending_request_lookup_matches_by_request_occurrence_or_call_id() {
    let cases = [
        ("req-1", "c9", true),
        ("occ-1", "c9", true),
        ("other", "c1", true),
        ("other", "c9", false),
    ];
    for (id, call_id, is_kept) in cases {
        let warnings = warnings_about(&waiting_for("req-1"), id, call_id, Vec::new()).await;
        assert_eq!(
            warnings.contains(KEPT),
            is_kept,
            "{id} {call_id}: {warnings}"
        );
        assert_eq!(
            warnings.contains(GONE),
            !is_kept,
            "{id} {call_id}: {warnings}"
        );
    }
}

#[tokio::test]
async fn test_a_response_that_a_later_result_answers_still_warns_while_its_request_is_pending() {
    let old = Message::tool(vec![Content::function_result("c1", "old")]);
    let warnings = warnings_about(&waiting_for("occ-1"), "other", "c1", vec![old]).await;
    assert!(warnings.contains(KEPT), "{warnings}");
}

#[tokio::test]
async fn test_rejection_result_answers_the_call_and_keeps_its_properties() {
    let mut call = call_with_id("c1", "guarded", "occ-1");
    let trace = ("trace".to_owned(), json!("t-1"));
    call.additional_properties.extend([trace]);
    let client = FakeClient::new([agent_framework_testkit::answer(vec![call]), say("done")]);
    let tools = [gives("guarded", "never").needs_approval()];
    let agent = TestAgent::with_history(&client, &tools);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let played = agent.run(&session, [decide(&paused, false)], false).await;
    let parts = contents(&played.response().messages).into_iter();
    let results = parts.filter(|content| content.as_function_result().is_some());
    let [result] = results.collect::<Vec<_>>()[..] else {
        panic!("one result");
    };
    let body = result.as_function_result().unwrap();
    assert_eq!(
        (body.call_id.as_str(), body.id.as_deref()),
        ("c1", Some("occ-1"))
    );
    assert_eq!(body.text(), REJECTED);
    let expected = json!({"trace": "t-1", "_approval_rejection_result": true});
    let properties = serde_json::to_value(&result.additional_properties).unwrap();
    assert_eq!(properties, expected);
    // The mark is only on the result.
    let history = saved_history(&session);
    let calls = contents(&history).into_iter();
    let calls = calls.filter(|content| content.as_function_call().is_some());
    for call in calls {
        assert_eq!(
            serde_json::to_value(&call.additional_properties).unwrap(),
            json!({"trace": "t-1"})
        );
    }
}
