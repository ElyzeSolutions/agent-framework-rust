//! The agent asks the caller to run a tool.

use std::sync::Arc;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_foundry_hosting::{AgentSource, InvalidHostedRequest, ParsedAgentRequest};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::FakeClient;
use serde_json::{Value, json};

use super::parse;
use crate::support::Caller;
use crate::support::sessions::Sessions;
use crate::support::tools::{Executed, agent, call, careful, lookup, script};

fn looking() -> FakeClient {
    let look = vec![Content::function_call("call-1", "lookup", "{}")];
    script([look, vec![Content::text("Hello.")]])
}

fn lookup_host(client: &FakeClient) -> InvocationsHost {
    let source = AgentSource::new(agent(client, vec![lookup()])).unwrap();
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

/// Reads `prompt`, or the ids in `approve` and `results`.
fn answers(host: InvocationsHost, is_stream: bool) -> InvocationsHost {
    parse(host, move |body| {
        let ids = |name: &str| {
            let ids = body[name].as_array().cloned().unwrap_or_default();
            let ids = ids.iter().filter_map(Value::as_str).map(str::to_owned);
            ids.collect::<Vec<_>>()
        };
        let turn = if let Some(prompt) = body["prompt"].as_str() {
            ParsedAgentRequest::new(prompt)
        } else {
            let approve = ids("approve").into_iter();
            let results = ids("results").into_iter();
            let approve = approve.map(|id| Content::approval_response(id, true, None));
            let results = results.map(|id| Content::function_result(id, "found"));
            ParsedAgentRequest::new(Message::new(Role::USER, approve.chain(results).collect()))
        };
        Ok::<_, InvalidHostedRequest>(turn.with_stream(is_stream))
    })
}

#[tokio::test]
async fn test_tool_that_the_caller_runs_needs_parse_input() {
    for is_stream in [false, true] {
        let caller = Caller::local(answers(lookup_host(&looking()), is_stream));
        let answer = caller.send(&json!({"prompt": "look"})).await;
        answer.text();
        let frames = answer.requests();
        assert_eq!(frames.len(), 1);
        // The caller runs it and gives the result back with the id of the call.
        assert_eq!(frames[0]["request_id"], "call-1");
        assert_eq!(frames[0]["data"]["type"], "function_call");
        assert_eq!(frames[0]["data"]["name"], "lookup");
        // Without a parser the host cannot take the result, so it does not ask for it.
        let failed = Caller::local(lookup_host(&looking()))
            .say("look", is_stream)
            .await;
        let (status, code, text) = failed.failure();
        assert_eq!((status, code.as_str()), (500, "invalid_agent_output"));
        assert!(text.contains("parse_input"));
        assert!(!failed.body.contains("request_info"));
    }
}

/// The model asks in one batch for an approval and for a tool of the caller.
fn mixed(is_stream: bool) -> (Caller, Executed, FakeClient) {
    let batch = vec![
        call("delete_file", "call-1", "/tmp/a"),
        Content::function_call("call-2", "lookup", "{}"),
    ];
    let client = script([batch, vec![Content::text("Both done.")]]);
    let executed = Executed::default();
    let tools = vec![careful("delete_file", &executed), lookup()];
    let source = AgentSource::new(agent(&client, tools)).unwrap();
    let host = InvocationsHost::new(source).sessions(Arc::new(Sessions::default()));
    (Caller::local(answers(host, is_stream)), executed, client)
}

#[tokio::test]
async fn test_batch_of_an_approval_and_a_caller_run_tool_is_answered_together() {
    for is_stream in [false, true] {
        let (caller, executed, client) = mixed(is_stream);
        let paused = caller.send(&json!({"prompt": "clean up"})).await;
        let frames = paused.requests();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["data"]["type"], "function_approval_request");
        assert_eq!(frames[1]["data"]["type"], "function_call");
        let ids = paused.request_ids();
        let answered = caller
            .send(&json!({"approve": [ids[0]], "results": [ids[1]]}))
            .await;
        // The result is no new input, so it can come with the decision.
        assert_eq!(answered.text(), "Both done.");
        assert_eq!(answered.requests().len(), 0);
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
        assert_eq!(client.calls(), 2);
    }
}

#[tokio::test]
async fn test_turn_that_leaves_an_approval_pending_sends_its_request_again() {
    for is_stream in [false, true] {
        let (caller, executed, client) = mixed(is_stream);
        let ids = caller
            .send(&json!({"prompt": "clean up"}))
            .await
            .request_ids();
        let partial = caller
            .send(&json!({"approve": [], "results": [ids[1]]}))
            .await;
        partial.text();
        // The agent still waits, and the caller sees it with the id that it has already.
        assert_eq!(partial.request_ids(), [ids[0].clone()]);
        assert_eq!(
            partial.requests()[0]["data"]["type"],
            "function_approval_request"
        );
        assert_eq!(executed.all().len(), 0);
        assert_eq!(client.calls(), 1);
        let answered = caller
            .send(&json!({"approve": [ids[0]], "results": []}))
            .await;
        assert_eq!(answered.text(), "Both done.");
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
    }
}

#[tokio::test]
async fn test_pause_that_the_host_cannot_send_is_not_recorded_in_the_session() {
    for is_stream in [false, true] {
        let client = looking();
        let caller = Caller::local(lookup_host(&client));
        let failed = caller.say("look", is_stream).await;
        assert_eq!(failed.failure().1, "invalid_agent_output");
        // A saved pause would wait for a result that this host never takes.
        assert_eq!(caller.say("hello", is_stream).await.text(), "Hello.");
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let texts: Vec<String> = requests[1].messages.visible().map(Message::text).collect();
        assert_eq!(texts, ["hello"]);
    }
}
