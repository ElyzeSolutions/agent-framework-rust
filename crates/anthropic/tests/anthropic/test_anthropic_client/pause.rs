//! Answers that the service pauses. The client asks for the rest.
//!
//! Some of these tests use an agent in Python. The client does all of it, so here they call the client.

use agent_framework_anthropic::client::AnthropicClient;
use agent_framework_anthropic::request::{HostedMcpServer, code_interpreter, web_search};
use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message};
use agent_framework_core::{ChatRequest, ResponseFormat, Tool};
use serde_json::{Value, json};

use crate::answers::{
    call_block, close_block, full_block, input_delta, open_block, text_events, turn,
};
use crate::requests::{Service, builder, client_of, message, send, streamed, whole, with_tools};

fn text(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

fn answer(id: &str, content: Value, reason: &str) -> Value {
    let mut answer = message(content, reason);
    answer["id"] = id.into();
    answer
}

fn ask(tools: Vec<Tool>) -> ChatRequest {
    ChatRequest::new(
        vec![Message::user("Research this topic.")],
        with_tools(tools),
    )
}

fn once(service: &Service) -> AnthropicClient {
    let builder = builder().model("claude-test").transport(service.clone());
    builder.max_continuations(1).build().unwrap()
}

fn texts(answer: &ChatResponse) -> Vec<String> {
    answer.messages.iter().map(Message::text).collect()
}

fn reason(answer: &ChatResponse) -> &str {
    answer.finish_reason.as_ref().unwrap().as_str()
}

#[test]
fn test_agent_continues_anthropic_pause_turn() {
    let service = Service::answers([
        answer("msg_paused", text("Still researching."), "pause_turn"),
        answer("msg_finished", text("Finished."), "end_turn"),
    ]);
    let found = send(&client_of(&service), whole(ask(vec![web_search()]))).unwrap();
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[1]["tools"], bodies[0]["tools"]);
    let sent = json!([
        crate::requests::user_text("Research this topic."),
        {"role": "assistant", "content": text("Still researching.")},
    ]);
    assert_eq!(bodies[1]["messages"], sent);
    assert_eq!(reason(&found), "stop");
    assert_eq!(texts(&found), ["Still researching.", "Finished."]);
    let usage = found.usage_details.unwrap();
    let counts: Vec<_> = usage.iter().collect();
    assert_eq!(
        counts,
        [
            ("input_token_count", Some(20)),
            ("output_token_count", Some(10))
        ]
    );
}

#[derive(serde::Deserialize, schemars::JsonSchema, Debug, PartialEq)]
struct Outcome {
    answer: String,
}

#[test]
fn test_streaming_pause_turn_preserves_message_boundaries_for_structured_output() {
    let last = text_events(0, "{\"answer\": \"done\"}");
    let service = Service::streams([
        turn(
            "msg_paused",
            &text_events(0, "Still researching."),
            "pause_turn",
        ),
        turn("msg_finished", &last, "end_turn"),
    ]);
    let mut request = ask(Vec::new());
    request.options.response_format = Some(ResponseFormat::of::<Outcome>());
    let found = send(&client_of(&service), streamed(request)).unwrap();
    let ids: Vec<_> = found
        .messages
        .iter()
        .map(|it| it.message_id.as_deref())
        .collect();
    assert_eq!(ids, [Some("msg_paused"), Some("msg_finished")]);
    assert_eq!(
        texts(&found),
        ["Still researching.", "{\"answer\": \"done\"}"]
    );
    let expected = Outcome {
        answer: "done".into(),
    };
    assert_eq!(found.parse::<Outcome>().unwrap(), Some(expected));
}

#[test]
fn test_streaming_pause_turn_separates_reused_server_tool_call_ids() {
    let search = |id: &str, query: &str| {
        let events = [
            open_block(
                0,
                call_block("server_tool_use", "srvtoolu_reused", "web_search"),
            ),
            input_delta(0, &json!({"query": query}).to_string()),
            close_block(0),
        ];
        turn(id, &events, "pause_turn")
    };
    let service = Service::streams([search("msg_first", "first"), search("msg_second", "second")]);
    let found = send(&once(&service), streamed(ask(vec![web_search()]))).unwrap();
    assert_eq!(found.messages.len(), 2);
    for (message, id, query) in [
        (&found.messages[0], "msg_first", "first"),
        (&found.messages[1], "msg_second", "second"),
    ] {
        assert_eq!(message.message_id.as_deref(), Some(id));
        let call = message.contents[0].as_function_call().unwrap();
        assert_eq!(call.call_id, "srvtoolu_reused");
        assert_eq!(Value::from(call.arguments_map()), json!({"query": query}));
    }
}

fn code_blocks() -> Value {
    json!([
        {"type": "server_tool_use", "id": "srvtoolu_code", "name": "code_execution",
         "input": {"code": "print('done')"}},
        {"type": "code_execution_tool_result", "tool_use_id": "srvtoolu_code", "content": {
            "type": "code_execution_result", "stdout": "done", "stderr": "", "return_code": 0, "content": []}},
    ])
}

fn kinds(answer: &ChatResponse) -> Vec<&str> {
    let contents = answer.messages.iter().flat_map(|it| &it.contents);
    contents.map(Content::type_name).collect()
}

/// The answer after one request, which stays paused.
fn stays_paused(service: &Service, request: ChatRequest) -> ChatResponse {
    let found = send(&client_of(service), request).unwrap();
    assert_eq!(service.requests().len(), 1);
    assert_eq!(reason(&found), "pause_turn");
    found
}

#[test]
fn test_non_streaming_code_execution_pause_turn_is_not_auto_continued() {
    let service = Service::answers([message(code_blocks(), "pause_turn")]);
    let found = stays_paused(&service, whole(ask(vec![code_interpreter()])));
    let expected = ["code_interpreter_tool_call", "code_interpreter_tool_result"];
    assert_eq!(kinds(&found), expected);
}

#[test]
fn test_streaming_code_execution_pause_turn_is_not_auto_continued() {
    let events = full_block(0, code_blocks()[0].clone());
    let service = Service::streams([turn("msg_code_pause", &events, "pause_turn")]);
    let found = stays_paused(&service, streamed(ask(vec![code_interpreter()])));
    assert_eq!(
        found.messages[0].message_id.as_deref(),
        Some("msg_code_pause")
    );
    assert_eq!(kinds(&found), ["code_interpreter_tool_call"]);
}

/// Python loses the input of the call. This client has it in the answer, and still does not go on alone.
#[test]
fn test_streaming_mcp_pause_turn_is_not_auto_continued() {
    let mut block = call_block("mcp_tool_use", "mcp_call", "search_docs");
    block["server_name"] = "docs".into();
    let events = [
        open_block(0, block),
        input_delta(0, "{\"query\": \"latest docs\"}"),
        close_block(0),
    ];
    let service = Service::streams([turn("msg_mcp_pause", &events, "pause_turn")]);
    let server = HostedMcpServer::new("docs", "https://example.com/mcp");
    let found = stays_paused(&service, streamed(ask(vec![server.into()])));
    let ContentKind::McpCall(call) = &found.messages[0].contents[0].kind else {
        panic!("{found:?}")
    };
    let input = call.arguments.as_ref().unwrap().to_map();
    assert_eq!(Value::from(input), json!({"query": "latest docs"}));
}

/// The second request and the answer after a hidden thought.
fn check_hidden_thought(service: &Service, request: ChatRequest) {
    let found = send(&client_of(service), request).unwrap();
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let expected = json!([
        {"type": "redacted_thinking", "data": "opaque"},
        {"type": "text", "text": "Still working."},
    ]);
    assert_eq!(bodies[1]["messages"][1]["content"], expected);
    assert_eq!(reason(&found), "stop");
    assert_eq!(texts(&found), ["Still working.", "Finished."]);
}

#[test]
fn test_non_streaming_redacted_thinking_pause_turn_continues() {
    let paused = json!([
        {"type": "redacted_thinking", "data": "opaque"}, {"type": "text", "text": "Still working."},
    ]);
    let service = Service::answers([
        answer("msg_redacted_pause", paused, "pause_turn"),
        answer("msg_finished", text("Finished."), "end_turn"),
    ]);
    check_hidden_thought(&service, whole(ask(Vec::new())));
}

#[test]
fn test_streaming_redacted_thinking_pause_turn_continues() {
    let hidden = full_block(0, json!({"type": "redacted_thinking", "data": "opaque"}));
    let paused = [hidden, text_events(1, "Still working.")].concat();
    let service = Service::streams([
        turn("msg_redacted_pause", &paused, "pause_turn"),
        turn("msg_finished", &text_events(0, "Finished."), "end_turn"),
    ]);
    check_hidden_thought(&service, streamed(ask(Vec::new())));
}

#[test]
fn test_anthropic_pause_turn_limit_preserves_finish_reason() {
    let paused = |number: u32| {
        let said = text(&format!("Paused {number}."));
        answer(&format!("msg_paused_{number}"), said, "pause_turn")
    };
    let service = Service::answers([paused(1), paused(2), paused(3)]);
    let found = send(&once(&service), whole(ask(vec![web_search()]))).unwrap();
    assert_eq!(service.requests().len(), 2);
    assert_eq!(reason(&found), "pause_turn");
    assert_eq!(texts(&found), ["Paused 1.", "Paused 2."]);
}

/// Nothing is lost without a word: the client goes on only when it can send all blocks again.
#[test]
fn test_pause_turn_replay_rejects_unsupported_native_tool_content() {
    let result =
        |kind: &str, inside: Value| json!({"type": kind, "tool_use_id": "call", "content": inside});
    let created =
        json!({"type": "text_editor_code_execution_create_result", "is_file_update": true});
    let blocks = [
        code_blocks()[0].clone(),
        code_blocks()[1].clone(),
        result(
            "bash_code_execution_tool_result",
            json!({"stdout": "a", "stderr": "", "return_code": 0}),
        ),
        json!({"type": "mcp_tool_use", "id": "call", "name": "search_docs", "server_name": "docs", "input": {}}),
        result("text_editor_code_execution_tool_result", created),
        result(
            "mcp_tool_result",
            json!([{"type": "text", "text": "mcp output"}]),
        ),
    ];
    for block in blocks {
        let service = Service::answers([message(json!([block]), "pause_turn")]);
        stays_paused(&service, whole(ask(Vec::new())));
        let events = turn("msg_1", &full_block(0, block), "pause_turn");
        stays_paused(&Service::streams([events]), streamed(ask(Vec::new())));
    }
}
