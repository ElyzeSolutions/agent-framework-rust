//! Calls that somebody else runs: the model service, or a tool that only the run knows.

use agent_framework_ag_ui::{AgUiOptions, PredictState};
use agent_framework_core::Turn;
use agent_framework_core::types::{Error, ErrorKind};

use super::*;

const DOCS: &str = "mcpr_docs";
const LABEL: &str = "Microsoft_Learn_MCP";

/// The service asks if it may search its documents.
fn docs_question(call: &Value) -> Reply {
    let call = joined(&[
        super::call("docs_search", DOCS, json!({"query": "azure"})),
        call.clone(),
    ]);
    let question = json!({"type": "function_approval_request", "id": DOCS, "function_call": call, "user_input_request": true});
    reply(&[json!([question])])
}

#[tokio::test]
async fn test_endpoint_canonical_resume_preserves_hosted_approval_for_provider() {
    let ran = Ran::new();
    // It has the same name as the tool of the service.
    let local = ran.free("docs_search", &["query"], "local");
    let call = json!({"hosted": true, "server_name": LABEL});
    let client = FakeClient::new([docs_question(&call), says("Done.")]);
    let agent = screen(&client, local);
    let thread = "thread-hosted-approval";
    let talk = Talk::new(agent.clone(), thread);
    let questions = talk.ask("Search the hosted docs").await;
    assert_eq!(each(&questions, "id"), json!([DOCS]));
    let schema = &questions[0]["responseSchema"];
    let names: Vec<_> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(set(&json!(names)), set(&json!(["approved", "accepted"])));
    assert_eq!(
        schema["anyOf"],
        json!([{"required": ["approved"]}, {"required": ["accepted"]}])
    );

    no_error(&talk.resume(&[agree(DOCS)]).await);
    assert_eq!(ran.all(), [""; 0]);
    let place = at(&format!("{SCOPE}/{thread}"));
    let waiting = agent.approvals().waiting(&place, false);
    assert_eq!(waiting, Vec::<String>::new());
    let contents = contents_in(&model_messages(&client));
    let responses = of_type(&contents, "function_approval_response");
    assert_eq!(len(&responses), 1);
    assert_eq!(responses[0]["id"], DOCS);
    assert_eq!(responses[0]["approved"], true);
    let call = &responses[0]["function_call"];
    assert_eq!(call["hosted"], true);
    assert_eq!(call["server_name"], LABEL);
    assert!(!has(call, "server_label"));

    no_error(&talk.resume(&[agree(DOCS)]).await);
    assert_eq!(client.calls(), 2);
    assert_eq!(ran.all(), [""; 0]);
}

#[tokio::test]
async fn test_endpoint_hosted_approval_becomes_indeterminate_when_provider_stream_fails() {
    let label = json!({"additional_properties": {"server_label": LABEL}});
    let broken = Error::new(ErrorKind::ChatClient, "provider stream failed").into();
    let client = FakeClient::new([docs_question(&label), broken]);
    let talk = Talk::new(screen(&client, NO_TOOLS), "thread-hosted-failure");
    talk.ask("Search the hosted docs").await;
    let events = talk.resume(&[agree(DOCS)]).await;
    assert_eq!(len(&codes(&events)), 1);

    let events = talk.resume(&[agree(DOCS)]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_INVALID"]));
    assert!(has(&last(&events)["message"], "indeterminate"));
    assert_eq!(client.calls(), 2);
}

/// A provider that adds a tool to each run. The agent alone does not have it.
fn injecting(tool: &Tool) -> Provider {
    let tool = tool.clone();
    Provider::new("tool_injector").before(move |turn: &mut Turn| turn.add_tool(tool.clone()))
}

// Python adds its middleware for approvals to the agent. Here the engine keeps the question without it.
#[tokio::test]
async fn test_endpoint_agent_approval_deferred_provider_tool_executes() {
    let ran = Ran::new();
    let write = ran.guarded("provider_write", &[], "wrote to disk");
    let client = FakeClient::new([
        calls("provider_write", "call_provider", "{}"),
        says("Done."),
    ]);
    let agent = ChatAgent::builder(client.clone()).provider(injecting(&write));
    let talk = Talk::new(AgUiAgent::new(agent.build().unwrap()), "thread-provider");
    let questions = talk.ask("Write something").await;
    assert_eq!(len(&questions), 1);
    assert!(text(&questions[0]["id"]).starts_with("af-call-"));
    assert_eq!(questions[0]["toolCallId"], "call_provider");
    assert_eq!(ran.all(), [""; 0]);

    let events = talk.resume(&[agree(questions[0]["id"].clone())]).await;
    no_error(&events);
    assert_eq!(ran.all(), ["provider_write"]);
    assert_eq!(
        results_in(&events),
        json!([["call_provider", "wrote to disk"]])
    );
    let contents = contents_in(&model_messages(&client));
    assert_eq!(of_type(&contents, "function_approval_response"), json!([]));
    assert!(!events.to_string().contains("Tool call invocation"));
}

#[tokio::test]
async fn test_endpoint_does_not_forward_resolved_local_approval_control_to_chat_client() {
    let id = "call_local_approval";
    let draft = json!({"document": "Approved draft"});
    let ran = Ran::new();
    let action = ran.guarded("local_action", &["document"], "By the server:");
    let call = call_with_id(id, "local_action", id, draft.clone());
    let client = FakeClient::new([reply(&[json!([call])]), says("Done.")]);
    let options = AgUiOptions::new()
        .state_field("document", json!({"type": "string"}))
        .predict(PredictState::new("document", "local_action", "document"))
        .confirm(false);
    let agent = screen_with(&client, action, options);
    let thread = "thread-local-approval";
    let talk = Talk::new(agent.clone(), thread);
    let questions = talk.ask("Run the local action").await;
    assert_eq!(each(&questions, "id"), json!([id]));

    let function = json!({"name": "local_action", "arguments": draft.to_string()});
    let approval = json!({"id": id, "call_id": id, "name": "local_action", "approved": true, "arguments": draft});
    let input = json!({
        "messages": [
            {"role": "user", "content": "Run the local action"},
            {"role": "assistant", "toolCalls": [{"id": id, "type": "function", "function": function}]},
            {"role": "tool", "toolCallId": id, "content": "Action already completed"},
            {"role": "user", "function_approvals": [approval]},
        ],
        "state": {"document": "Old draft"},
        "resume": [agree(id)],
    });
    let events = talk.send(&input).await;
    assert_eq!(ran.all(), ["local_action:Approved draft"]);
    let place = at(&format!("{SCOPE}/{thread}"));
    let waiting = agent.approvals().waiting(&place, false);
    assert_eq!(waiting, Vec::<String>::new());
    let states = each(&of_type(&events, "STATE_SNAPSHOT"), "snapshot");
    assert!(items(&states).any(|state| *state == draft), "{states}");
    let contents = contents_in(&model_messages(&client));
    assert_eq!(of_type(&contents, "function_approval_response"), json!([]));
    let results = of_type(&contents, "function_result");
    assert_eq!(
        each(&results, "result"),
        json!(["By the server: Approved draft"])
    );
}
