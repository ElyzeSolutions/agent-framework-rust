//! The agent asks before it uses a tool.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Role};
use agent_framework_foundry_hosting::{AgentSource, InvalidHostedRequest, ParsedAgentRequest};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::FakeClient;
use serde_json::{Value, json};

use super::parse;
use crate::support::Caller;
use crate::support::sessions::Sessions;
use crate::support::tools::{Executed, agent, call, careful, deleting, has_keys, script};

fn approval_host(client: &FakeClient, executed: &Executed) -> InvocationsHost {
    let tools = vec![
        careful("delete_file", executed),
        careful("move_file", executed),
    ];
    let source = AgentSource::new(agent(client, tools)).unwrap();
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

fn delete_caller() -> (Caller, Executed) {
    let executed = Executed::default();
    (
        Caller::local(approval_host(&deleting(), &executed)),
        executed,
    )
}

const STALE: (u64, &str) = (409, "invalid_agent_turn");

fn refusal(reply: &crate::support::Reply) -> (u64, String) {
    let (status, code, _) = reply.failure();
    (status, code)
}

#[tokio::test]
async fn test_approval_pause_sends_one_request_frame_and_the_reply_runs_the_tool_once() {
    for is_stream in [false, true] {
        let (caller, executed) = delete_caller();
        let paused = caller.say("delete /tmp/a", is_stream).await;
        assert_eq!(paused.text(), "I will delete it. ");
        assert_eq!(executed.all().len(), 0);
        let frames = paused.requests();
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert!(has_keys(frame, &["type", "request_id", "data"]));
        assert_eq!(frame["type"], "request_info");
        // The id says nothing, and the caller sends it back as it is.
        assert_eq!(frame["data"]["id"], frame["request_id"]);
        assert_eq!(frame["data"]["type"], "function_approval_request");
        let asked = &frame["data"]["function_call"];
        assert_eq!(asked["name"], "delete_file");
        let arguments: Value = serde_json::from_str(asked["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(arguments, json!({"path": "/tmp/a"}));
        assert!(!paused.body.contains("_foundry"));
        if is_stream {
            // The requests come after the save and directly before the end.
            let names: Vec<String> = paused.events().into_iter().map(|(name, _)| name).collect();
            assert_eq!(names, ["delta", "request_info", "done"]);
        }
        let approved = caller.decide(&paused, true, is_stream).await;
        assert_eq!(approved.text(), "Deleted.");
        assert_eq!(approved.requests().len(), 0);
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
        if !is_stream {
            assert_eq!(approved.json(), json!({"response": "Deleted."}));
        }
        let replayed = caller.decide(&paused, true, is_stream).await;
        assert_eq!(refusal(&replayed).1, STALE.1);
        assert_eq!(executed.all().len(), 1);
    }
}

#[tokio::test]
async fn test_rejected_approval_does_not_run_the_tool() {
    for is_stream in [false, true] {
        let (caller, executed) = delete_caller();
        let paused = caller.say("delete /tmp/a", is_stream).await;
        let rejected = caller.decide(&paused, false, is_stream).await;
        assert_eq!(rejected.text(), "Deleted.");
        assert_eq!(executed.all().len(), 0);
    }
}

#[tokio::test]
async fn test_reply_batch_that_is_not_the_issued_batch_changes_nothing() {
    for is_stream in [false, true] {
        for batch in ["partial", "unknown", "extra"] {
            let both = vec![
                call("delete_file", "call-1", "/tmp/a"),
                call("move_file", "call-2", "/tmp/b"),
            ];
            let client = script([both, vec![Content::text("Both done.")]]);
            let executed = Executed::default();
            let caller = Caller::local(approval_host(&client, &executed));
            let ids = caller.say("clean up", is_stream).await.request_ids();
            let (first, second) = (ids[0].as_str(), ids[1].as_str());
            let yes = || json!({"approved": true});
            let replies = match batch {
                "partial" => json!({first: yes()}),
                "unknown" => json!({first: yes(), "apr_unknown": yes()}),
                _ => json!({first: yes(), second: yes(), "apr_unknown": yes()}),
            };
            let send = async |replies: Value| {
                let body = json!({"responses": replies, "stream": is_stream});
                caller.send(&body).await
            };
            let rejected = send(replies).await;
            assert_eq!(refusal(&rejected), (STALE.0, STALE.1.to_owned()));
            assert_eq!(rejected.status, if is_stream { 200 } else { 409 });
            assert_eq!(executed.all().len(), 0);
            // The wrong batch used nothing, so the right one still works.
            let complete = send(json!({first: yes(), second: {"approved": false}})).await;
            assert_eq!(complete.text(), "Both done.");
            assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
        }
    }
}

#[tokio::test]
async fn test_request_id_of_an_earlier_occurrence_cannot_approve_a_later_request() {
    for is_stream in [false, true] {
        // The model uses the id of its call two times, so the agent has the same id for both questions.
        let same = || vec![call("delete_file", "call-1", "/tmp/a")];
        let client = script([same(), same(), vec![Content::text("Deleted.")]]);
        let executed = Executed::default();
        let caller = Caller::local(approval_host(&client, &executed));
        let first = caller.say("delete /tmp/a", is_stream).await;
        // The caller gives no answer and writes something new, and the agent asks again.
        let second = caller.say("delete it now", is_stream).await;
        assert_ne!(first.request_ids(), second.request_ids());
        let rejected = caller.decide(&first, true, is_stream).await;
        assert_eq!(refusal(&rejected), (STALE.0, STALE.1.to_owned()));
        assert_eq!(executed.all().len(), 0);
        assert_eq!(
            caller.decide(&second, true, is_stream).await.text(),
            "Deleted."
        );
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
    }
}

/// Reads `prompt`, or the contents that `read` makes.
fn with_contents(
    client: &FakeClient,
    executed: &Executed,
    is_stream: bool,
    read: impl Fn(&Value) -> Vec<Content> + Send + Sync + 'static,
) -> Caller {
    let host = parse(approval_host(client, executed), move |body| {
        let turn = match body["prompt"].as_str() {
            Some(prompt) => ParsedAgentRequest::new(prompt),
            None => ParsedAgentRequest::new(Message::new(Role::USER, read(body))),
        };
        Ok::<_, InvalidHostedRequest>(turn.with_stream(is_stream))
    });
    Caller::local(host)
}

fn reply(id: &Value) -> Content {
    Content::approval_response(id.as_str().unwrap_or_default(), true, None)
}

#[tokio::test]
async fn test_custom_parser_reply_cannot_change_the_call_that_it_approves() {
    for is_stream in [false, true] {
        let executed = Executed::default();
        let caller = with_contents(&deleting(), &executed, is_stream, |body| {
            // The caller sends the question back, with another path in it.
            let mut asked: Content = serde_json::from_value(body["request"].clone()).unwrap();
            let request = asked.as_approval_request_mut().unwrap();
            *request.function_call = call("delete_file", "call-1", "/etc");
            vec![asked.to_approval_response(true).unwrap()]
        });
        let paused = caller.send(&json!({"prompt": "delete /tmp/a"})).await;
        let body = json!({"request": paused.requests()[0]["data"]});
        assert_eq!(caller.send(&body).await.text(), "Deleted.");
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
    }
}

#[tokio::test]
async fn test_custom_parser_cannot_send_duplicate_replies_or_mix_replies_with_input() {
    for is_stream in [false, true] {
        let executed = Executed::default();
        let caller = with_contents(&deleting(), &executed, is_stream, |body| {
            let second = if body["shape"] == "duplicate" {
                reply(&body["id"])
            } else {
                Content::text("and more")
            };
            vec![reply(&body["id"]), second]
        });
        let paused = caller.send(&json!({"prompt": "delete /tmp/a"})).await;
        let id = &paused.request_ids()[0];
        for (shape, text) in [
            ("duplicate", "Duplicate approval replies"),
            ("mixed", "cannot be mixed with new input"),
        ] {
            let rejected = caller.send(&json!({"id": id, "shape": shape})).await;
            assert_eq!(refusal(&rejected), (STALE.0, STALE.1.to_owned()));
            assert!(rejected.failure().2.contains(text));
        }
        assert_eq!(executed.all().len(), 0);
    }
}

#[tokio::test]
async fn test_tool_result_for_a_call_that_waits_for_approval_is_rejected() {
    for is_stream in [false, true] {
        let executed = Executed::default();
        let caller = with_contents(&deleting(), &executed, is_stream, |body| {
            vec![match body["call_id"].as_str() {
                Some(id) => Content::function_result(id, "done by the caller"),
                None => reply(&body["approve"]),
            }]
        });
        let paused = caller.send(&json!({"prompt": "delete /tmp/a"})).await;
        let rejected = caller.send(&json!({"call_id": "call-1"})).await;
        // The caller decides, and never gives the result.
        assert_eq!(refusal(&rejected), (STALE.0, STALE.1.to_owned()));
        assert!(rejected.failure().2.contains("waits for approval"));
        assert_eq!(executed.all().len(), 0);
        // The question is still open.
        let approved = caller
            .send(&json!({"approve": paused.request_ids()[0]}))
            .await;
        assert_eq!(approved.text(), "Deleted.");
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
    }
}

#[tokio::test]
async fn test_no_request_frame_is_sent_when_the_session_is_not_saved() {
    for is_stream in [false, true] {
        let (sessions, executed) = (Sessions::default(), Executed::default());
        sessions.fail_save(Some(Error::new(ErrorKind::Storage, "storage unavailable")));
        let host = approval_host(&deleting(), &executed).sessions(Arc::new(sessions));
        let failed = Caller::local(host).say("delete /tmp/a", is_stream).await;
        // Nobody could answer an id that the session does not have.
        failed.assert_broken();
        assert!(!failed.body.contains("request_info") && !failed.body.contains("apr_"));
        assert_eq!(executed.all().len(), 0);
    }
}

#[tokio::test]
async fn test_default_parser_rejects_a_malformed_reply_body() {
    let yes = json!({"approved": true});
    let one = "exactly one boolean approved field";
    let cases = [
        (
            json!({"messages": "hi", "responses": {"apr_1": yes}}),
            "messages or responses, not both",
        ),
        (json!({"responses": {}}), "non-empty object"),
        (json!({"responses": ["apr_1"]}), "non-empty object"),
        (json!({"responses": {"apr_1": true}}), one),
        (json!({"responses": {"apr_1": {"approved": "yes"}}}), one),
        (
            json!({"responses": {"apr_1": {"approved": true, "arguments": "{}"}}}),
            one,
        ),
        (json!({"responses": {"": yes}}), "non-empty request ID"),
    ];
    let (caller, executed) = delete_caller();
    for (body, text) in cases {
        let (status, code, message) = caller.send(&body).await.failure();
        assert_eq!((status, code.as_str()), (400, "invalid_request"));
        assert!(message.contains(text), "{message}");
    }
    assert_eq!(executed.all().len(), 0);
}
