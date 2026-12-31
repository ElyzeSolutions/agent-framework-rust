//! The client below the tool loop and below an agent.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, SlidingWindowStrategy, TruncationStrategy, annotate,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{
    Content, ContentKind, ContinuationToken, ErrorKind, Message, Result, Role,
};
use agent_framework_core::{
    Agent as _, ChatContext, ChatOptions, ChatRequest, Compaction, CompactionStrategy as _,
    Instructions, MiddlewareSet, Session, Tool, ToolChoice, from_fn,
};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::request::local_shell;
use agent_framework_testkit::{Play, Played, contents, tool};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, Method, StatusCode};
use serde_json::{Value, json};

use crate::answers;
use crate::requests::{builder, client, list, map, only, types};

/// A service that gives these answers, one for each request, in the form that the request wants.
#[derive(Clone, Default)]
struct Script {
    answers: Arc<Mutex<VecDeque<Value>>>,
    seen: Arc<Mutex<Vec<TransportRequest>>>,
}

impl Script {
    fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        Self {
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            seen: Arc::default(),
        }
    }

    fn client(&self) -> OpenAiChatClient {
        let builder = builder().model("test-model").transport(self.clone());
        builder.build().unwrap()
    }

    fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The body of each request.
    fn bodies(&self) -> Vec<Value> {
        let requests = self.requests();
        let bodies = requests.iter();
        bodies
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    }
}

/// The same answer as events: each item starts, gets its text, and ends.
fn events(answer: &Value) -> String {
    let mut events = Vec::new();
    let mut start = answer.clone();
    answers::set(&mut start, json!({"status": "in_progress", "output": []}));
    events.push(json!({"type": "response.created", "response": start}));
    for (index, item) in list(&answer["output"]).iter().enumerate() {
        let mut event = |kind: &str, fields: Value| {
            let mut event = json!({"type": kind, "output_index": index});
            answers::set(&mut event, fields);
            events.push(event);
        };
        event("response.output_item.added", json!({"item": item}));
        if item["type"] == "function_call" {
            let fields = json!({"item_id": item["id"], "delta": item["arguments"]});
            event("response.function_call_arguments.delta", fields);
        }
        if item["type"] == "message" {
            let text = &item["content"][0]["text"];
            let fields = json!({"item_id": item["id"], "content_index": 0, "delta": text});
            event("response.output_text.delta", fields);
        }
        event("response.output_item.done", json!({"item": item}));
    }
    events.push(json!({"type": "response.completed", "response": answer}));
    answers::body(&events)
}

impl Transport for Script {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let answer = self.answers.lock().unwrap().pop_front();
        let answer = answer.expect("the script has an answer for each request");
        let text = if request.call.streamed {
            events(&answer)
        } else {
            answer.to_string()
        };
        self.seen.lock().unwrap().push(request);
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), Body::full(text));
        Box::pin(async { Ok(answer) })
    }
}

/// An answer with this id and this output.
fn reply(id: &str, output: Value) -> Value {
    answers::with(json!({"id": id, "output": output}))
}

fn says(text: &str) -> Value {
    json!({
        "type": "message",
        "id": "msg_done",
        "role": "assistant",
        "status": "completed",
        "content": [{"type": "output_text", "text": text, "annotations": [], "logprobs": []}],
    })
}

fn calls(call_id: &str, name: &str, arguments: Value) -> Value {
    json!({
        "type": "function_call",
        "id": format!("fc_{call_id}"),
        "call_id": call_id,
        "name": name,
        "arguments": arguments.to_string(),
        "status": "completed",
    })
}

/// A command for a shell on this machine.
fn local_call(call_id: &str, commands: Value) -> Value {
    json!({
        "type": "shell_call",
        "id": format!("sh_{call_id}"),
        "call_id": call_id,
        "action": {"commands": commands, "timeout_ms": 30_000},
        "environment": {"type": "local"},
        "status": "completed",
    })
}

/// A command that the service ran in its container, and its output.
fn hosted_call() -> [Value; 2] {
    [
        json!({
            "type": "shell_call",
            "id": "sh_hosted",
            "call_id": "call_hosted",
            "action": {"commands": ["pwd"], "timeout_ms": 30_000, "max_output_length": 4096},
            "environment": {"type": "container_reference", "container_id": "container-1"},
            "status": "completed",
        }),
        json!({
            "type": "shell_call_output",
            "id": "sh_hosted_output",
            "call_id": "call_hosted",
            "output": [{
                "stdout": "/workspace",
                "stderr": "",
                "outcome": {"type": "exit", "exit_code": 0},
            }],
            "status": "completed",
        }),
    ]
}

/// The shell of this machine. It answers each command with this text.
fn shell(output: &'static str) -> Tool {
    local_shell(tool("local_exec", &["command"], move |_| output.to_owned())).unwrap()
}

fn with(tools: &[Tool], store: Option<bool>) -> ChatOptions {
    ChatOptions {
        tools: tools.to_vec(),
        store,
        ..ChatOptions::default()
    }
}

async fn play(service: &Script, options: ChatOptions, is_streamed: bool) -> Played {
    let play = Play::with_client(service.client(), options);
    play.run(is_streamed).await
}

fn input(body: &Value) -> Vec<Value> {
    list(&body["input"])
}

#[tokio::test]
async fn test_agent_triggered_compaction_rejects_native_service_continuation_aliases() {
    for (name, value) in [
        ("previous_response_id", "resp_existing"),
        ("conversation", "conv_existing"),
    ] {
        for is_streamed in [false, true] {
            let service = Script::default();
            let rule = TruncationStrategy::new(2, 1).unwrap();
            let strategy = AgentTriggeredCompactionStrategy::new(rule).unwrap();
            let mut options = with(&[], Some(false));
            options.extra = map(json!({name: value}));
            let play = Play::with_client(service.client(), options);
            let play = play.request(|request| request.compaction = Compaction::new(strategy));
            let error = play.run(is_streamed).await.end.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
            assert!(error.message().contains("service-managed continuation"));
            assert_eq!(service.requests().len(), 0);
        }
    }
}

#[test]
fn test_agent_accepts_openai_chat_clients() {
    let agent = ChatAgent::builder(client()).instructions("test agent");
    let agent = agent.build().unwrap();
    assert_eq!(agent.client().info().model.as_deref(), Some("test-model"));
    assert!(!agent.info().id.is_empty());
    let instructions = agent.options().instructions.clone();
    assert_eq!(instructions, Some(Instructions::Text("test agent".into())));
}

/// How a program continues: with all messages, from an answer, or in a conversation of the service.
const CONTINUATIONS: [&str; 3] = ["stateless", "response", "conversation"];

#[tokio::test]
async fn test_empty_local_shell_output_survives_mixed_tool_continuation() {
    for continuation in CONTINUATIONS {
        for is_streamed in [false, true] {
            mixed_continuation(continuation, is_streamed).await;
        }
    }
}

async fn mixed_continuation(continuation: &str, is_streamed: bool) {
    let [hosted, output] = hosted_call();
    let shell_call = local_call("call_empty", json!([]));
    let ordinary_call = calls("call_ordinary", "ordinary_tool", json!({}));
    let mut first = reply(
        "resp_first",
        json!([hosted, output, shell_call, ordinary_call]),
    );
    let mut last = reply("resp_final", json!([says("done")]));
    if continuation == "conversation" {
        for reply in [&mut first, &mut last] {
            answers::set(reply, json!({"conversation": {"id": "conv_fixture"}}));
        }
    }
    let service = Script::new([first, last]);
    let ordinary = tool("ordinary_tool", &[], |_| "ordinary result".to_owned());
    let shell = shell("nobody sees it");
    let options = with(
        &[shell.clone(), ordinary.clone()],
        Some(continuation != "stateless"),
    );
    let played = play(&service, options, is_streamed).await;
    let is_empty_result = |content: &&Content| {
        let ContentKind::ShellResult(result) = &content.kind else {
            return false;
        };
        result.call_id.as_deref() == Some("call_empty")
    };
    if is_streamed {
        assert_eq!(played.contents().filter(is_empty_result).count(), 1);
    }
    let answer = played.response();
    assert_eq!(answer.messages.last().unwrap().text(), "done");
    let all = contents(&answer.messages).into_iter();
    assert_eq!(all.filter(is_empty_result).count(), 1);
    assert_eq!((shell.call_count(), ordinary.call_count()), (0, 1));

    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let next = input(&bodies[1]);
    let of_call = |kind: &str, call_id: &str| -> Vec<Value> {
        let items = only(&next, kind).into_iter();
        items
            .filter(|item| item["call_id"] == call_id)
            .cloned()
            .collect()
    };
    let expected = json!({"type": "shell_call_output", "call_id": "call_empty", "output": []});
    assert_eq!(of_call("shell_call_output", "call_empty"), [expected]);
    let results = of_call("function_call_output", "call_ordinary");
    assert_eq!(results.len(), 1);
    if continuation != "stateless" {
        let kinds = types(&next);
        assert!(!kinds.contains(&"shell_call") && !kinds.contains(&"function_call"));
        assert!(next.iter().all(|item| item["call_id"] != "call_hosted"));
        let (key, value) = if continuation == "conversation" {
            ("conversation", "conv_fixture")
        } else {
            ("previous_response_id", "resp_first")
        };
        assert_eq!(bodies[1][key], value);
    }
}

/// The second run continues the answer of the first one, as an agent does. The session keeps no raw items of a service, so a run that
/// sends all messages again cannot send the call.
#[tokio::test]
async fn test_local_shell_tool_requires_approval_before_function_loop_execution() {
    let call = local_call("local-shell-call-1", json!(["python --version"]));
    let service = Script::new([
        reply("resp-1", json!([call])),
        reply("resp-2", json!([says("Python 3.13.0")])),
    ]);
    let shell = shell("Python 3.13.0").needs_approval();
    let session = Session::new();
    let run = |message: Message, conversation: Option<String>| {
        let mut options = with(std::slice::from_ref(&shell), None);
        options.conversation_id = conversation;
        let play = Play::with_client(service.client(), options);
        play.session(&session).messages(vec![message]).whole()
    };
    let paused = run(Message::user("What Python version is available?"), None).await;
    let paused = paused.unwrap().response;
    assert_eq!(shell.call_count(), 0);
    assert_eq!(service.requests().len(), 1);
    let asked = contents(&paused.messages).into_iter();
    let asked: Vec<_> = asked
        .filter_map(|content| content.to_approval_response(true).ok())
        .collect();
    assert_eq!(asked.len(), 1);
    let approval = Message::new(Role::USER, asked);
    run(approval, paused.conversation_id).await.unwrap();
    assert_eq!(shell.call_count(), 1);
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let next = input(&bodies[1]);
    let outputs = only(&next, "shell_call_output");
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["call_id"], "local-shell-call-1");
    assert_eq!(outputs[0]["output"][0]["stdout"], "Python 3.13.0");
}

#[tokio::test]
async fn test_mixed_shell_calls_only_invoke_explicit_local_shell_call() {
    let [hosted, output] = hosted_call();
    let local = local_call("local-shell-call-1", json!(["python --version"]));
    let prefix = says("Checking shell environments");
    let first = reply("resp-1", json!([prefix, hosted, output, local]));
    let service = Script::new([first, reply("resp-2", json!([says("Python 3.13.0")]))]);
    let shell = shell("Python 3.13.0");
    let options = with(std::slice::from_ref(&shell), Some(false));
    play(&service, options, false).await.end.unwrap();
    assert_eq!(shell.call_count(), 1);
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let next = input(&bodies[1]);
    let kinds = [
        "message",
        "message",
        "shell_call",
        "shell_call_output",
        "shell_call",
        "shell_call_output",
    ];
    assert_eq!(types(&next), kinds);
    let text = &next[1]["content"][0]["text"];
    assert_eq!(text, "Checking shell environments");
    let own_output = json!({
        "type": "shell_call_output",
        "call_id": "local-shell-call-1",
        "output": [{
            "stdout": "Python 3.13.0",
            "stderr": "",
            "outcome": {"type": "exit", "exit_code": 0},
        }],
    });
    assert_eq!(next[2..], [hosted, output, local, own_output]);
}

#[tokio::test]
async fn test_tool_loop_store_false_replays_encrypted_reasoning_group() {
    let reasoning = json!({
        "type": "reasoning",
        "id": "rs_local_only",
        "content": [],
        "summary": [],
        "encrypted_content": "encrypted-reasoning",
    });
    let call = calls("call_123", "get_weather", json!({"location": "Amsterdam"}));
    let text = "The weather in Amsterdam is sunny.";
    let service = Script::new([
        reply("resp-1", json!([reasoning, call])),
        reply("resp-2", json!([says(text)])),
    ]);
    let weather = tool("get_weather", &["location"], |_| "sunny".to_owned());
    let mut options = with(&[weather], Some(false));
    options.tool_choice = Some(ToolChoice::function("get_weather"));
    let played = play(&service, options, false).await;
    assert_eq!(played.response().messages.last().unwrap().text(), text);
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    for body in &bodies {
        assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    }
    let next = input(&bodies[1]);
    let expected = json!({
        "type": "reasoning",
        "id": "rs_local_only",
        "summary": [],
        "encrypted_content": "encrypted-reasoning",
    });
    assert_eq!(only(&next, "reasoning"), [&expected]);
    let calls = only(&next, "function_call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], "fc_call_123");
    let outputs = only(&next, "function_call_output");
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["call_id"], "call_123");
}

#[tokio::test]
async fn test_stateless_search_replay_keeps_search_pair_after_sliding_window_compaction() {
    let part = |value: Value| {
        let content: Content = serde_json::from_value(value).unwrap();
        Message::new(Role::ASSISTANT, vec![content])
    };
    let messages = vec![
        Message::user("older turn"),
        part(json!({
            "type": "text_reasoning", "id": "rs_1", "text": "thinking", "protected_data": "encrypted",
        })),
        part(json!({
            "type": "search_tool_call", "call_id": "fs_1", "tool_name": "file_search",
            "arguments": {"queries": ["kestrel"]},
        })),
        part(json!({
            "type": "search_tool_result", "call_id": "fs_1", "tool_name": "file_search",
            "result": {"results": []},
        })),
        Message::user("next turn"),
    ];
    let mut messages = MessageList::from(messages);
    annotate(&mut messages, None);
    let window = SlidingWindowStrategy::new(2).unwrap();
    let window = window.preserve_system(false);
    window.compact(&mut messages).await.unwrap();
    let roles: Vec<_> = messages.visible().map(|one| one.role.clone()).collect();
    let assistant = Role::ASSISTANT;
    assert_eq!(
        roles,
        [assistant.clone(), assistant.clone(), assistant, Role::USER]
    );

    let mut request = ChatRequest::new(Vec::<Message>::new(), with(&[], Some(false)));
    request.messages = messages;
    let input = client().prepare(&request).unwrap().input;
    assert_eq!(types(&input), ["reasoning", "file_search_call", "message"]);
    assert_eq!(input[0]["encrypted_content"], "encrypted");
    assert_eq!(input[1]["id"], "fs_1");
}

/// The service finished the work behind the token. The loop gets it one time and not again for each round.
async fn resumes_once(middleware: MiddlewareSet, is_streamed: bool) {
    let email = tool("send_email", &["to"], |_| "sent".to_owned());
    let call = calls("call_1", "send_email", json!({"to": "bob"}));
    let service = Script::new([
        reply("resp_bg", json!([call])),
        reply("resp_next", json!([says("Email sent.")])),
    ]);
    let mut options = with(std::slice::from_ref(&email), None);
    let token = map(json!({"response_id": "resp_bg"}));
    options.continuation_token = Some(ContinuationToken(token));
    let play = Play::with_client(service.client(), options)
        .config(|config| config.limits.model_calls = 4)
        .middleware(middleware);
    let played = play.run(is_streamed).await;
    let last = played.response().messages.last().unwrap();
    assert_eq!(last.text(), "Email sent.");
    assert_eq!(email.call_count(), 1);
    let requests = service.requests();
    let sent: Vec<_> = requests
        .iter()
        .map(|request| (&request.method, request.path.as_str()))
        .collect();
    let expected = [
        (&Method::GET, "responses/resp_bg"),
        (&Method::POST, "responses"),
    ];
    assert_eq!(sent.len(), 2);
    for ((method, path), (expected, start)) in sent.into_iter().zip(expected) {
        assert_eq!(method, expected);
        assert!(path.starts_with(start), "{path}");
    }
    let body: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(body["previous_response_id"], "resp_bg");
}

#[tokio::test]
async fn test_streaming_resume_with_tools_runs_the_tool_once() {
    resumes_once(MiddlewareSet::new(), true).await;
}

#[tokio::test]
async fn test_resume_with_tools_runs_the_tool_once_when_middleware_replaces_options() {
    for is_streamed in [false, true] {
        let replace = from_fn(|context: &mut ChatContext, next| {
            context.request.options = context.request.options.clone();
            Box::pin(async move { next.run(context).await })
        });
        resumes_once(MiddlewareSet::new().with_chat(replace), is_streamed).await;
    }
}
