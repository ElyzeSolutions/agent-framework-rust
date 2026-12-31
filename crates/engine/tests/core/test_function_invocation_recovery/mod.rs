//! What a session has after a run that failed, and what the next run does with it. The tests are in modules by topic.

mod aborted_batch;
mod aborted_replay;
mod host_results;
mod invalidation;
mod local_record;
mod pairing;
mod per_service_call;
mod retry_input;
mod service_abort;
mod service_failure;
mod termination;
mod used_approvals;

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, Message, Role};
use agent_framework_core::{ChatRequest, ClientInfo, Session, Tool, ToolChoice, ToolError};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{
    FakeClient, Played, Requests, TestAgent, answer, contents, results, tool,
};
use serde_json::json;

/// The text of a call that a person refused.
const REJECTED: &str = "Error: Tool call invocation was rejected by user.";

const ABORT_RESULT: &str =
    "Error: Tool execution was aborted by middleware before a result was produced.";

/// The error of a result in JSON. The real text never leaves the process.
const IN_JSON: &str = "FunctionInvocationError";

/// No input.
pub(crate) const NOTHING: [Message; 0] = [];

/// A call without arguments.
pub(crate) fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, "{}")
}

/// A call with an id of the framework, which tells calls with one `call_id` apart.
fn call_with_id(call_id: &str, name: &str, id: &str) -> Content {
    let mut content = call(call_id, name);
    content.as_function_call_mut().unwrap().id = Some(id.to_owned());
    content
}

/// One answer of the model with this call.
pub(crate) fn calls(call_id: &str, name: &str) -> ChatResponse {
    answer(vec![call(call_id, name)])
}

/// The same answer in this conversation of the service.
fn on(conversation: &str, mut response: ChatResponse) -> ChatResponse {
    response.conversation_id = Some(conversation.to_owned());
    response
}

/// A tool without arguments that gives this text.
fn gives(name: &str, text: &'static str) -> Tool {
    tool(name, &[], move |_| text.to_owned())
}

/// The tool of most tests.
fn lookup() -> Tool {
    gives("lookup", "found")
}

/// The tool of the caller.
fn host_tool() -> Tool {
    Tool::declaration("host_tool", "", json!({"type": "object"}))
}

/// The answers of a person to all requests of a run, in one message.
fn decide(paused: &Played, is_yes: bool) -> Message {
    let contents = contents(&paused.response().messages).into_iter();
    let answers = contents.filter_map(|content| content.to_approval_response(is_yes).ok());
    let answers: Vec<_> = answers.collect();
    assert_ne!(answers.len(), 0);
    Message::new(Role::USER, answers)
}

/// The result of the caller for each call that a run left to it.
fn host_answer(paused: &Played) -> Message {
    let contents = contents(&paused.response().messages).into_iter();
    let calls = contents
        .filter(|content| content.user_input_request && content.as_function_call().is_some());
    let results: Vec<_> = calls
        .filter_map(|call| answer_to(call, "host result"))
        .collect();
    assert_ne!(results.len(), 0);
    Message::tool(results)
}

/// Each result in a request: its `call_id` and its text.
fn sent_results(request: &ChatRequest) -> Vec<(String, String)> {
    let results = results(request.messages.visible()).into_iter();
    let owned = results.map(|(call_id, text)| (call_id.to_owned(), text.to_owned()));
    owned.collect()
}

/// A result as the record of the session has it.
fn real(call_id: &str, text: &str) -> (String, String, Option<String>) {
    (call_id.to_owned(), text.to_owned(), None)
}

/// The result of a call that a stop of its batch ended.
fn aborted(call_id: &str) -> (String, String, Option<String>) {
    (
        call_id.to_owned(),
        ABORT_RESULT.to_owned(),
        Some(IN_JSON.to_owned()),
    )
}

/// A tool that ends with this signal.
fn signals(name: &str, signal: impl Fn() -> ToolError + Send + Sync + 'static) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    let run = move |_: agent_framework_core::types::JsonMap, _| {
        std::future::ready(Err::<String, _>(signal()))
    };
    Tool::with_schema(name, "", schema, run)
}

/// A tool that stops the batch and the run.
fn refuses(name: &str, text: &'static str) -> Tool {
    signals(name, move || ToolError::Abort(failure(text)))
}

/// A tool that ends the run with this result.
fn halts(name: &str, text: &'static str) -> Tool {
    signals(name, move || {
        ToolError::EndRun(Some(vec![Content::text(text)]))
    })
}

fn failure(text: &str) -> Error {
    Error::new(ErrorKind::MiddlewareFailure, text)
}

/// A model whose service keeps the conversation.
fn storing(client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

/// An agent on a service that keeps the conversation. The recorder is the outermost middleware.
fn on_service(client: &FakeClient, tools: &[Tool]) -> (TestAgent, Requests, Session) {
    let requests = Requests::new();
    let agent = TestAgent::new(client, tools).chat(requests.clone());
    (agent, requests, Session::new())
}

/// The run failed with this text.
pub(crate) fn assert_failed(played: &Played, text: &str) {
    let error = played.end.as_ref().unwrap_err();
    assert!(error.to_string().contains(text), "{error}");
}

/// The `call_id` of each result in a request.
fn result_ids(request: &ChatRequest) -> Vec<String> {
    let contents = contents(request.messages.visible()).into_iter();
    contents
        .filter_map(Content::as_function_result)
        .map(|result| result.call_id.clone())
        .collect()
}

/// The request only gives the results of these calls, in this conversation.
fn assert_settles(request: &ChatRequest, conversation: &str, call_ids: &[&str]) {
    assert_eq!(request.options.tool_choice, Some(ToolChoice::NONE));
    assert_eq!(
        request.options.conversation_id.as_deref(),
        Some(conversation)
    );
    assert_eq!(result_ids(request), call_ids);
}
