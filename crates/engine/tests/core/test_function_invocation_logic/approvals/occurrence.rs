//! A provider can use a `call_id` again. The framework id names one call, and only this call.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, keys};
use agent_framework_testkit::{FakeClient, Logs, Play, answer, options};
use serde_json::json;

use super::{
    asked, call_of, guarded, hosted_call, id_of, is_idle, is_settled, local_call, record, resume,
    seen, sent_kinds, stored, user, waiting, yes,
};

fn current(arguments: serde_json::Value) -> Content {
    let call = local_call(
        "af-call-current",
        "provider-call",
        "guarded_write",
        arguments,
    );
    Content::approval_request("af-call-current", call)
}

#[tokio::test]
async fn test_occurrence_aware_approval_rejects_stale_reused_call_id_response() {
    let (tool, calls) = guarded("guarded_write");
    let call = |id: &str, value: u32| {
        answer(vec![local_call(
            id,
            "provider-reused",
            "guarded_write",
            json!({"value": value}),
        )])
    };
    let client = FakeClient::new([call("af-call-first", 1), call("af-call-second", 2)]);
    let session = Session::new();
    let mut requests = Vec::new();
    for _ in 0..2 {
        let play = Play::new(&client, options(std::slice::from_ref(&tool))).session(&session);
        requests.extend(asked(&play.whole().await.unwrap().response.messages));
    }
    let logs = Logs::start();
    let (client, _) = resume(&[tool], &session, vec![user(vec![yes(&requests[0])])]).await;
    assert!(is_idle(&calls));
    assert_eq!(sent_kinds(&client).len(), 0);
    assert_eq!(waiting(&session), ["af-call-second"]);
    assert!(logs.warnings()[0].contains("occurrence identity"));
}

#[tokio::test]
async fn test_occurrence_aware_approval_mismatched_identity_does_not_consume_pending() {
    for id in ["", "provider-reused", "af-call-other"] {
        let session = Session::new();
        let call = local_call(
            "af-call-current",
            "provider-reused",
            "guarded_write",
            json!({}),
        );
        record(
            &session,
            &[Content::approval_request("af-call-current", call)],
        );
        let (tool, calls) = guarded("guarded_write");
        let without_id = super::super::empty_call("provider-reused", "guarded_write");
        let answer = Content::approval_response(id, true, Some(without_id));
        let (client, _) = resume(&[tool], &session, vec![user(vec![answer])]).await;
        assert!(is_idle(&calls), "id {id:?}");
        assert_eq!(sent_kinds(&client).len(), 0, "id {id:?}");
        assert_eq!(waiting(&session), ["af-call-current"], "id {id:?}");
    }
}

#[tokio::test]
async fn test_occurrence_aware_approval_can_retry_after_mismatched_identity() {
    let session = Session::new();
    record(&session, &[current(json!({"value": "trusted"}))]);
    let (tool, calls) = guarded("guarded_write");
    let wrong = Content::approval_response("af-call-stale", true, None);
    let tools = [tool];
    let (client, _) = resume(&tools, &session, vec![user(vec![wrong])]).await;
    assert_eq!(sent_kinds(&client).len(), 0);
    assert_eq!(waiting(&session), ["af-call-current"]);
    assert!(is_idle(&calls));

    let right = Content::approval_response("af-call-current", true, None);
    let (client, end) = resume(&tools, &session, vec![user(vec![right])]).await;
    assert_eq!(sent_kinds(&client), ["function_call", "function_result"]);
    let results = super::outcome(&end.response);
    assert_eq!(results, [("provider-call", "guarded_write result")]);
    assert_eq!(seen(&calls), [json!({"value": "trusted"})]);
    assert!(is_settled(&session));
}

#[tokio::test]
async fn test_occurrence_aware_approval_binds_without_embedded_function_call() {
    let session = Session::new();
    record(&session, &[current(json!({"value": "trusted"}))]);
    let (tool, calls) = guarded("guarded_write");
    let bare = Content::approval_response("af-call-current", true, None);
    let (client, _) = resume(&[tool], &session, vec![user(vec![bare])]).await;
    let requests = client.requests();
    let sent = &requests[0].messages.entries()[0].message.contents[0];
    let expected = current(json!({"value": "trusted"}));
    assert_eq!(sent.as_function_call().unwrap(), call_of(&expected));
    assert_eq!(seen(&calls), [json!({"value": "trusted"})]);
    assert!(is_settled(&session));
}

#[tokio::test]
async fn test_occurrence_aware_legacy_request_id_rebounds_to_occurrence_id() {
    let session = Session::new();
    let request = current(json!({"value": "trusted"}));
    let call = request.as_approval_request().unwrap().function_call.clone();
    let old = Content::approval_request("provider-call", *call);
    record(&session, std::slice::from_ref(&old));
    let (tool, calls) = guarded("guarded_write");
    let logs = Logs::start();
    let (_, end) = resume(&[tool], &session, vec![user(vec![yes(&old)])]).await;
    assert!(logs.warnings()[0].contains("the id of an old request"));
    assert_eq!(seen(&calls), [json!({"value": "trusted"})]);
    let result = end.response.messages[0].contents[0]
        .as_function_result()
        .unwrap();
    assert_eq!(result.id.as_deref(), Some("af-call-current"));
    assert_eq!(result.call_id, "provider-call");
}

#[tokio::test]
async fn test_legacy_serialized_pending_approval_resumes_once_with_migration_warning() {
    let session = Session::new();
    let state = json!({"pending_approval_requests": [{
        "type": "function_approval_request",
        "id": "legacy-call",
        "function_call": {
            "type": "function_call",
            "call_id": "legacy-call",
            "name": "guarded_write",
            "arguments": {"value": "stored"},
        },
        "user_input_request": true,
    }]});
    session.set(keys::APPROVALS, state);
    let mut changed =
        Content::function_call("legacy-call", "guarded_write", r#"{"value": "client"}"#);
    changed.as_function_call_mut().unwrap().id = None;
    let answer = Content::approval_response("legacy-call", true, Some(changed));
    let (tool, calls) = guarded("guarded_write");
    let logs = Logs::start();
    let tools = [tool];
    resume(&tools, &session, vec![user(vec![answer.clone()])]).await;
    assert!(logs.warnings()[0].contains("an old session"));
    assert_eq!(seen(&calls), [json!({"value": "stored"})]);
    assert!(is_settled(&session), "{}", stored(&session));

    resume(&tools, &session, vec![user(vec![answer])]).await;
    assert_eq!(seen(&calls).len(), 1);
}

#[tokio::test]
async fn test_hosted_approval_keeps_provider_issued_request_id() {
    let session = Session::new();
    let mut call = hosted_call("hosted-call", "hosted_search", json!({}), "hosted");
    call.as_function_call_mut().unwrap().id = Some("af-call-local-occurrence".to_owned());
    record(
        &session,
        &[Content::approval_request("provider-approval-id", call)],
    );
    let answer = Content::approval_response("provider-approval-id", true, None);
    let (client, _) = resume(&[], &session, vec![user(vec![answer])]).await;
    let requests = client.requests();
    let sent = &requests[0].messages.entries()[0].message.contents[0];
    assert_eq!(id_of(sent), "provider-approval-id");
    assert_eq!(call_of(sent).call_id, "hosted-call");
}
