//! A person decides before a tool runs, and the host answers its own calls.

mod asking;
mod binding;
mod budget;
mod changed;
mod consent;
mod decisions;
mod deferred;
mod errors;
mod history;
mod hosted;
mod matching;
mod mixed;
mod occurrence;
mod reading;
mod resuming;
mod stateful;
mod stateless;
mod stateless_reuse;
mod unbound;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, Content, ContentKind, FunctionCall, JsonMap, Message, Role,
};
use agent_framework_core::{Session, Tool, ToolContext, keys};
use agent_framework_engine::LoopAnswer;
use agent_framework_testkit::{FakeClient, Play, Played, options};
use serde_json::{Value, json};

/// What the model says next.
const DONE: &str = "done";

/// The arguments of all calls that ran.
type Seen = Arc<Mutex<Vec<JsonMap>>>;

/// A tool that takes all arguments, remembers them and answers `<name> result`.
fn spy(name: &str) -> (Tool, Seen) {
    let seen = Seen::default();
    let (calls, result) = (Arc::clone(&seen), format!("{name} result"));
    let run = move |arguments: JsonMap, _: ToolContext| {
        calls.lock().unwrap().push(arguments);
        std::future::ready(result.clone())
    };
    (
        Tool::with_schema(name, "", json!({"type": "object"}), run),
        seen,
    )
}

/// A [`spy`] that a person must approve.
fn guarded(name: &str) -> (Tool, Seen) {
    let (tool, seen) = spy(name);
    (tool.needs_approval(), seen)
}

/// True when no call ran.
fn is_idle(calls: &Seen) -> bool {
    calls.lock().unwrap().is_empty()
}

fn seen(calls: &Seen) -> Vec<Value> {
    let calls = calls.lock().unwrap();
    calls.iter().cloned().map(Value::Object).collect()
}

/// A call with a framework id.
fn local_call(id: &str, call_id: &str, name: &str, arguments: Value) -> Content {
    let arguments: JsonMap = serde_json::from_value(arguments).unwrap();
    let mut call = Content::function_call(call_id, name, arguments);
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    call
}

/// A call of a tool that the service runs on this server.
fn hosted_call(call_id: &str, name: &str, arguments: Value, server: &str) -> Content {
    let arguments: JsonMap = serde_json::from_value(arguments).unwrap();
    let mut call = Content::function_call(call_id, name, arguments);
    let label = ("server_label".to_owned(), json!(server));
    call.additional_properties.extend([label]);
    call
}

fn yes(request: &Content) -> Content {
    request.to_approval_response(true).unwrap()
}

fn no(request: &Content) -> Content {
    request.to_approval_response(false).unwrap()
}

fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

/// Results that stand in the conversation.
fn from_tool(contents: Vec<Content>) -> Message {
    Message::new(Role::TOOL, contents)
}

/// The request for this call. It has the framework id of the call.
fn request_for(call: &Content) -> Content {
    let id = call.as_function_call().unwrap().id.clone();
    Content::approval_request(id.unwrap(), call.clone())
}

/// The same call as the caller gets it: the caller must run it.
fn for_host(mut call: Content) -> Content {
    call.user_input_request = true;
    call
}

/// A tool that the caller runs.
fn host_tool(name: &str) -> Tool {
    Tool::declaration(name, "Handled by the caller", json!({"type": "object"}))
}

/// A result of the caller. `id` is the framework id of the call.
fn host_result(id: Option<&str>, call_id: &str, text: &str) -> Content {
    let mut result = Content::function_result(call_id, text);
    result.as_function_result_mut().unwrap().id = id.map(str::to_owned);
    result
}

/// One run of a conversation without a session.
async fn alone(
    client: &FakeClient,
    tools: &[Tool],
    messages: Vec<Message>,
    is_streamed: bool,
) -> Played {
    let play = Play::new(client, options(tools)).messages(messages);
    play.run(is_streamed).await
}

/// All approval requests in these messages.
fn asked<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<Content> {
    let contents = messages.into_iter().flat_map(|message| &message.contents);
    let requests = contents.filter(|content| content.as_approval_request().is_some());
    requests.cloned().collect()
}

/// The call in a request or in an answer.
fn call_of(content: &Content) -> &FunctionCall {
    let call = match content.as_approval_request() {
        Some(request) => &request.function_call,
        None => content
            .as_approval_response()
            .unwrap()
            .function_call
            .as_ref()
            .unwrap(),
    };
    call.as_function_call().unwrap()
}

fn id_of(content: &Content) -> &str {
    match content.as_approval_request() {
        Some(request) => &request.id,
        None => &content.as_approval_response().unwrap().id,
    }
}

/// Puts requests into a session, as a run did that asked for them.
fn record(session: &Session, requests: &[Content]) {
    let requests: Vec<_> = requests.iter().map(Content::to_json).collect();
    let state = json!({"pending_approval_requests": requests});
    session.set(keys::APPROVALS, state);
}

/// The record in the session, as JSON. It is `null` when there is none.
fn stored(session: &Session) -> Value {
    let state = session.state().unwrap();
    state.get(keys::APPROVALS).cloned().unwrap_or_default()
}

/// The ids of the requests that still wait.
fn waiting(session: &Session) -> Vec<String> {
    let state = stored(session);
    let requests = state["pending_approval_requests"].as_array().cloned();
    let requests = requests.unwrap_or_default();
    let ids = requests
        .iter()
        .map(|request| request["id"].as_str().unwrap().to_owned());
    ids.collect()
}

/// The text of a call that a person refused.
const REFUSED: &str = "Error: Tool call invocation was rejected by user.";

/// One run of a conversation that has a session.
async fn turn(
    client: &FakeClient,
    tools: &[Tool],
    session: &Session,
    messages: Vec<Message>,
    is_streamed: bool,
) -> Played {
    let play = Play::new(client, options(tools)).session(session);
    play.messages(messages).run(is_streamed).await
}

/// The type names of the parts of each message.
fn shape(messages: &[Message]) -> Vec<Vec<&str>> {
    let messages = messages.iter();
    messages
        .map(|message| agent_framework_testkit::kinds([message]))
        .collect()
}

/// The type names of the parts of each update.
fn shown(played: &Played) -> Vec<Vec<&str>> {
    let updates = played.updates.iter();
    let updates = updates.map(|update| update.contents.iter().map(Content::type_name).collect());
    updates.collect()
}

/// One run with this session and this input. The model says `done`.
async fn resume(
    tools: &[Tool],
    session: &Session,
    messages: Vec<Message>,
) -> (FakeClient, LoopAnswer) {
    let client = FakeClient::new([agent_framework_testkit::say(DONE)]);
    let play = Play::new(&client, options(tools))
        .session(session)
        .messages(messages);
    let answer = play.whole().await.unwrap();
    (client, answer)
}

/// True when nothing waits for a decision.
fn is_settled(session: &Session) -> bool {
    waiting(session).is_empty()
}

/// The type names of all parts that the model got in its last request.
fn sent_kinds(client: &FakeClient) -> Vec<String> {
    let requests = client.requests();
    let messages = requests.last().unwrap().messages.visible();
    let kinds = agent_framework_testkit::kinds(messages);
    kinds.into_iter().map(str::to_owned).collect()
}

/// The results in an answer: `call_id` and text.
fn outcome(response: &ChatResponse) -> Vec<(&str, &str)> {
    agent_framework_testkit::results(&response.messages)
}

/// The calls and results that the model got in its last request, in their order: `name()` for a call, and the text of a result.
fn exchange(client: &FakeClient) -> Vec<String> {
    let requests = client.requests();
    let messages = requests.last().unwrap().messages.visible();
    let contents = messages.flat_map(|message| &message.contents);
    let lines = contents.filter_map(|content| match &content.kind {
        ContentKind::FunctionCall(call) => Some(format!("{}()", call.name)),
        ContentKind::FunctionResult(result) => Some(result.text().to_owned()),
        _ => None,
    });
    lines.collect()
}
