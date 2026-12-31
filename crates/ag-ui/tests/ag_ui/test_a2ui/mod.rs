//! Surfaces that a second model designs.
//!
//! In Python an agent can leave the calls of its tools to the adapter of A2UI. Here each agent runs its own tools, so the planner of
//! these tests is a real agent with a prepared model.

mod approvals;
mod batches;
mod context;
mod limits;
mod middleware;
mod painting;
mod plan;
mod wrapper;

use std::sync::Arc;

use agent_framework_ag_ui::{
    A2UI_SCHEMA_CONTEXT, A2ui, A2uiAgent, A2uiContext, check_a2ui_components,
};
use agent_framework_core::types::{AgentResponseUpdate, Content, ContentKind, Error, ErrorKind};
use agent_framework_core::{Agent, IntoTools, RunRequest};
use agent_framework_testkit::{FakeClient, Reply, in_time};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::support::{NO_TOOLS, as_json, call, calls, chat_agent, items, objects, reply, says};

/// The model of the agent wants one surface and talks about it then.
fn planner() -> FakeClient {
    FakeClient::new([wants("g1", json!({"intent": "create"})), says("Done.")])
}

fn wants(call_id: &str, arguments: Value) -> Reply {
    calls("generate_a2ui", call_id, arguments)
}

/// A surface that passes the check.
fn card() -> Value {
    json!([{"id": "root", "component": "Card"}])
}

/// The call with these components, in three parts.
fn painted(components: &Value) -> Reply {
    let text = json!({"surfaceId": "s1", "components": components}).to_string();
    let part = |range: &str| json!([call("render_a2ui", "r1", range)]);
    reply(&[part(&text[..8]), part(&text[8..20]), part(&text[20..])])
}

/// A model that always designs these components.
fn designer(components: &Value) -> FakeClient {
    let components = components.clone();
    FakeClient::new((0..20).map(|_| painted(&components)))
}

fn a2ui(designer: &FakeClient) -> A2ui {
    A2ui::new(Arc::new(designer.clone()))
}

/// The agent of these tests without a tool of its own.
fn agent(planner: &FakeClient, designer: &FakeClient) -> A2uiAgent {
    agent_with(planner, NO_TOOLS, designer)
}

fn agent_with(planner: &FakeClient, tools: impl IntoTools, designer: &FakeClient) -> A2uiAgent {
    A2uiAgent::new(Arc::new(chat_agent(planner, tools)), a2ui(designer))
}

/// The context of a client with these components.
fn components_of_client(schema: impl Into<Value>) -> A2uiContext {
    let entry = json!([{"description": A2UI_SCHEMA_CONTEXT, "value": schema.into()}]);
    A2uiContext::from_entries(&objects(&entry))
}

/// `(kind, id or name, value)` of each part that the reader sees.
async fn drive(agent: &dyn Agent) -> Vec<Value> {
    drive_with(agent, RunRequest::new("make a card")).await
}

async fn drive_with(agent: &dyn Agent, request: RunRequest) -> Vec<Value> {
    let (kinds, error) = try_drive(agent, request).await;
    assert!(error.is_none(), "the run failed: {error:?}\n{kinds:?}");
    kinds
}

async fn try_drive(agent: &dyn Agent, request: RunRequest) -> (Vec<Value>, Option<Error>) {
    let mut stream = agent.respond(request);
    in_time(async {
        let mut kinds = Vec::new();
        while let Some(update) = stream.next().await {
            match update {
                Ok(update) => kinds.extend(kinds_of(&update)),
                Err(error) => return (kinds, Some(error)),
            }
        }
        (kinds, None)
    })
    .await
}

fn kinds_of(update: &AgentResponseUpdate) -> Vec<Value> {
    let kind = |content: &Content| match &content.kind {
        ContentKind::FunctionCall(call) => json!(["call", call.name, call.arguments]),
        ContentKind::FunctionResult(result) => json!(["result", result.call_id, result.text()]),
        ContentKind::Text(text) => json!(["text", text.text]),
        ContentKind::ApprovalRequest(request) => {
            let call = request.function_call.as_function_call().unwrap();
            json!(["approval", call.name, request.id])
        }
        other => panic!("an unexpected part: {other:?}"),
    };
    update.contents.iter().map(kind).collect()
}

/// The parts of one kind with this name or id.
fn of<'a>(kinds: &'a [Value], kind: &str, name: &str) -> Vec<&'a Value> {
    let is_it = |part: &&Value| part[0] == kind && part[1] == name;
    kinds.iter().filter(is_it).collect()
}

/// The result of a call for a surface as JSON.
fn envelope_of(kinds: &[Value], call_id: &str) -> Value {
    let results = of(kinds, "result", call_id);
    assert_eq!(results.len(), 1, "{kinds:?}");
    serde_json::from_str(results[0][2].as_str().unwrap()).unwrap()
}

fn envelope(kinds: &[Value]) -> Value {
    envelope_of(kinds, "g1")
}

/// The codes of all mistakes in all tries.
fn mistakes(envelope: &Value) -> Vec<&str> {
    assert_eq!(envelope["code"], "a2ui_recovery_exhausted");
    let attempts = items(&envelope["attempts"]);
    let errors = attempts.flat_map(|attempt| items(&attempt["errors"]));
    errors
        .map(|error| error["code"].as_str().unwrap())
        .collect()
}

/// The one operation with this name.
fn operation<'a>(envelope: &'a Value, name: &str) -> &'a Value {
    let mut found = items(&envelope["a2ui_operations"]).filter_map(|it| it.get(name));
    let operation = found.next();
    operation.unwrap_or_else(|| panic!("no {name} in {envelope}"))
}

/// The names of the tools in a request to the model.
fn tools_in(client: &FakeClient, place: usize) -> Vec<String> {
    let tools = &client.requests()[place].options.tools;
    tools.iter().map(|tool| tool.name().to_owned()).collect()
}

fn failure(kind: ErrorKind, text: &str) -> Error {
    Error::new(kind, text)
}
