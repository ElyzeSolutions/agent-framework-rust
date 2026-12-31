//! `core/tests/test_security.py`.

mod approvals;
mod enforcement;
mod guard;
mod hidden_arguments;
mod hiding;
mod items;
mod labels;
mod messages;
mod provider_config;
mod provider_history;
mod provider_sessions;
mod quarantine;
mod replayed;
mod rewritten;
mod secured;
mod tiers;
mod tracking;
mod variable_arguments;
mod variables;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    Endpoint, Middleware, MiddlewareFuture, Next, Tool, ToolCall, ToolContext, ToolError,
};
use agent_framework_security::{
    CallLabels, Confidentiality, Integrity, Label, LabelTracker, PRINCIPALS, Principals,
    VariableReference,
};
use serde_json::{Value, json};

/// The JSON of one person.
fn person(user: &str) -> Value {
    json!([{"tenant_id": "tenant-a", "user_id": user}])
}

/// The metadata of a label for one person.
fn person_metadata(user: &str) -> JsonMap {
    JsonMap::from_iter([(PRINCIPALS.to_owned(), person(user))])
}

/// A label for one person.
fn label_for(user: &str) -> Label {
    Label {
        confidentiality: Confidentiality::UserIdentity,
        metadata: person_metadata(user),
        ..Label::default()
    }
}

/// One person as a destination.
fn principals(user: &str) -> Principals {
    Principals::read(&person(user)).unwrap()
}

fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// The step behind the chain, as in the loop.
struct Last;

impl Endpoint<ToolCall> for Last {
    fn call<'a>(&'a self, call: &'a mut ToolCall) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(call.run_tool(None))
    }
}

type Chain<'a> = &'a [Arc<dyn Middleware<ToolCall>>];

async fn run(chain: Chain<'_>, call: &mut ToolCall) -> Result<(), ToolError> {
    Next::new(chain, &Last).run(call).await
}

/// A call without a session.
fn call(tool: &Tool, arguments: Value) -> ToolCall {
    ToolCall::new(tool.clone(), map(arguments), ToolContext::default())
}

/// Runs a call that must end well.
async fn track(tracker: &Arc<LabelTracker>, tool: &Tool, arguments: Value) -> ToolCall {
    let mut call = call(tool, arguments);
    let chain = [Arc::clone(tracker) as _];
    run(&chain, &mut call).await.unwrap();
    call
}

type Seen = Arc<Mutex<Vec<JsonMap>>>;

/// A tool that takes everything, remembers its arguments and gives these contents.
fn source(name: &str, policy: Value, contents: Vec<Content>) -> (Tool, Seen) {
    let seen = Seen::default();
    let calls = Arc::clone(&seen);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(name, "", schema, move |arguments: JsonMap, _| {
        calls.lock().unwrap().push(arguments);
        std::future::ready(contents.clone())
    });
    let tool = tool.change(|spec| spec.additional_properties = map(policy));
    (tool, seen)
}

/// A [`source`] that gives one text.
fn gives(policy: Value, text: &str) -> Tool {
    source("test_function", policy, vec![Content::text(text)]).0
}

/// A text that comes with a claim about itself.
fn claims(text: &str, claim: Value) -> Content {
    let mut content = Content::text(text);
    let claim = ("security_label".to_owned(), claim);
    content.additional_properties.extend([claim]);
    content
}

fn trusted() -> Value {
    json!({"source_integrity": "trusted"})
}

fn output(call: &ToolCall) -> &[Content] {
    call.output.as_deref().unwrap()
}

fn text(content: &Content) -> &str {
    content.as_text().unwrap()
}

fn result_label(call: &ToolCall) -> Label {
    let labels = call.metadata.get::<CallLabels>().unwrap();
    labels.result.clone().unwrap()
}

fn is_reference(content: &Content) -> bool {
    content.additional_properties.get("_variable_reference") == Some(&Value::Bool(true))
}

/// The reference in the place of a hidden content.
fn reference(content: &Content) -> VariableReference {
    assert!(is_reference(content));
    serde_json::from_str(text(content)).unwrap()
}

/// What stands behind a reference, and its label.
fn hidden(tracker: &LabelTracker, content: &Content) -> (Value, Label) {
    let id = reference(content).variable_id;
    let variable = tracker.scope(None).variables().get(&id).unwrap().unwrap();
    (variable.content, variable.label)
}

fn context_label(tracker: &LabelTracker) -> Label {
    tracker.scope(None).context_label().unwrap()
}

/// Hides a content in the state without a session. The answer is its id.
fn store(tracker: &LabelTracker, content: impl Into<Value>, label: &Label) -> String {
    let store = tracker.scope(None).variables();
    store.store(content, label).unwrap()
}

fn untrusted(confidentiality: Confidentiality) -> Label {
    Label::new(Integrity::Untrusted, confidentiality)
}

fn hides() -> Arc<LabelTracker> {
    Arc::new(LabelTracker::new())
}

fn shows() -> Arc<LabelTracker> {
    Arc::new(LabelTracker::new().show_untrusted())
}
