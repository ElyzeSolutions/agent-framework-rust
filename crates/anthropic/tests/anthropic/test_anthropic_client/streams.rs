//! Streams with calls of tools.

use agent_framework_anthropic::request::{McpServer, shell};
use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, ErrorKind,
    FunctionCall, Message, Role,
};
use agent_framework_core::{ChatClient, ChatRequest, Tool};
use agent_framework_testkit::tool;
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{
    call_block, close_block, collect, delta_of_message, input_delta, open_block, start, stream,
    stream_blocks, text_events, turn,
};
use crate::live::{LiveService, contents, next};
use crate::requests::{
    Service, assistant, builder, client_of, message, run, saved, streamed, whole, with_tools, write,
};

/// The parts of calls: name, id and arguments.
fn calls(contents: &[Content]) -> Vec<(String, String, String)> {
    let calls = contents.iter().filter_map(Content::as_function_call);
    let part = |call: &FunctionCall| {
        let arguments = match &call.arguments {
            Some(Arguments::Text(text)) => text.clone(),
            Some(Arguments::Map(map)) => Value::from(map.clone()).to_string(),
            None => String::new(),
        };
        (call.name.clone(), call.call_id.clone(), arguments)
    };
    calls.map(part).collect()
}

fn parts(expected: [(&str, &str, &str); 3]) -> Vec<(String, String, String)> {
    let own =
        |(name, id, arguments): (&str, &str, &str)| (name.into(), id.into(), arguments.into());
    expected.map(own).into()
}

#[test]
fn test_parse_contents_from_anthropic_input_json_delta_no_duplicate_name() {
    let events = [
        open_block(0, call_block("tool_use", "call_123", "get_weather")),
        input_delta(0, "{\"location\":"),
        input_delta(0, "\"San Francisco\"}"),
        close_block(0),
    ];
    let read = stream_blocks(&events, "tool_use");
    let expected = [
        ("get_weather", "call_123", "{}"),
        ("", "call_123", "{\"location\":"),
        ("", "call_123", "\"San Francisco\"}"),
    ];
    assert_eq!(calls(&read.parts()), parts(expected));
}

#[test]
fn test_parse_contents_server_tool_use_input_json_delta_is_hosted_fragment() {
    let events = [
        open_block(
            0,
            call_block("server_tool_use", "srvtoolu_abc", "web_search"),
        ),
        input_delta(0, "{\"query\": \"latest"),
        input_delta(0, " news\"}"),
        close_block(0),
    ];
    let read = stream_blocks(&events, "end_turn");
    let expected = [
        ("web_search", "srvtoolu_abc", "{}"),
        ("", "srvtoolu_abc", "{\"query\": \"latest"),
        ("", "srvtoolu_abc", " news\"}"),
    ];
    let live = read.parts();
    assert_eq!(calls(&live), parts(expected));
    let own = json!({"server_tool_block": {"type": "server_tool_use"}});
    assert_eq!(live[0].additional_properties["anthropic"], own);
    let contents = read.contents();
    assert_eq!(contents.len(), 1);
    for content in live.iter().chain(&contents) {
        let call = content.as_function_call().unwrap();
        assert!(call.informational_only && call.hosted);
    }
    let call = contents[0].as_function_call().unwrap();
    assert_eq!(
        Value::from(call.arguments_map()),
        json!({"query": "latest news"})
    );
    let expected = json!({"role": "assistant", "content": [{
        "type": "server_tool_use", "id": "srvtoolu_abc", "name": "web_search",
        "input": {"query": "latest news"},
    }]});
    assert_eq!(write(&[saved(&assistant(contents))]).unwrap(), [expected]);
}

/// Python loses these inputs. Here a reader never sees them as open calls either, and the answer has them.
#[test]
fn test_parse_contents_mcp_and_code_execution_input_json_delta_ignored() {
    for (kind, name) in [
        ("mcp_tool_use", "search_docs"),
        ("server_tool_use", "code_execution"),
    ] {
        let events = [
            open_block(0, call_block(kind, "call_abc", name)),
            input_delta(0, "{\"query\": \"latest news\"}"),
        ];
        let read = stream(&[&[start("msg_1")], &events[..]].concat());
        let parts = read.parts();
        assert_eq!(parts.len(), 1, "{kind}: {parts:?}");
        assert_eq!(calls(&parts).len(), 0);
        let read = stream_blocks(&[&events[..], &[close_block(0)]].concat(), "end_turn");
        assert_eq!(calls(&read.contents()).len(), 0);
    }
}

/// The answer after a tool result, with the updates of this client.
fn after_a_result(change: impl Fn(&mut ChatResponseUpdate)) -> ChatResponse {
    let result = ChatResponseUpdate {
        role: Some(Role::TOOL),
        ..ChatResponseUpdate::new(vec![Content::function_result("call_1", "some result")])
    };
    let mut joiner = ChatResponseJoiner::new();
    joiner.push(result).unwrap();
    let block = open_block(0, call_block("tool_use", "call_2", "get_weather"));
    for mut update in stream_blocks(&[block, close_block(0)], "tool_use").updates {
        change(&mut update);
        joiner.push(update).unwrap();
    }
    joiner.finish().unwrap()
}

#[test]
fn test_process_stream_event_message_start_role_prevents_tool_use_collapse() {
    let answer = after_a_result(|_| {});
    let roles: Vec<_> = answer.messages.iter().map(|it| it.role.clone()).collect();
    assert_eq!(roles, [Role::TOOL, Role::ASSISTANT]);
    assert_eq!(calls(&answer.messages[1].contents)[0].1, "call_2");
}

/// Why the role and the id of the first update matter.
#[test]
fn test_process_stream_event_message_start_without_role_reproduces_bug() {
    let answer = after_a_result(|update| {
        update.role = None;
        update.message_id = None;
    });
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, Role::TOOL);
    assert_eq!(calls(&answer.messages[0].contents).len(), 1);
}

#[test]
fn test_streaming_local_tool_call_invalid_terminal_sequences_raise() {
    for (closes, reason, stops) in [
        (true, "max_tokens", true),
        (true, "refusal", true),
        (false, "tool_use", true),
        (true, "tool_use", false),
    ] {
        let mut block = call_block("tool_use", "local-call", "local_tool");
        block["input"] = json!({"value": "a"});
        let mut events = vec![start("invalid-response"), open_block(0, block)];
        events.extend(closes.then(|| close_block(0)));
        events.push(delta_of_message(reason));
        events.extend(stops.then(|| json!({"type": "message_stop"})));
        let read = stream(&events);
        assert_eq!(
            read.error().kind(),
            ErrorKind::ResponseInvalidated,
            "{reason}"
        );
        assert!(read.error().to_string().contains("Anthropic invalidated"));
        assert_eq!(calls(&read.parts()).len(), 1);
    }
}

fn request(text: &str, tools: Vec<Tool>) -> ChatRequest {
    let messages = vec![Message::user(text)];
    streamed(ChatRequest::new(messages, with_tools(tools)))
}

/// The start of a call for a tool.
fn begin(id: &str, block: Value) -> [Value; 2] {
    [start(id), open_block(0, block)]
}

#[tokio::test]
async fn test_streaming_provider_error_after_local_call_is_wrapped_as_invalidation() {
    let (service, [side]) = LiveService::new();
    let client = builder()
        .model("claude-test")
        .transport(service)
        .build()
        .unwrap();
    side.push(&begin(
        "invalid-response",
        call_block("tool_use", "local-call", "local_tool"),
    ));
    side.fail();
    let read = collect(client.respond(request("run", Vec::new()))).await;
    let error = read.error();
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
    let mut causes =
        std::iter::successors(std::error::Error::source(error), |error| error.source());
    assert!(causes.any(|cause| cause.to_string().contains("peer stream failed")));
}

fn local_shell(name: &str) -> Tool {
    shell(tool(name, &["command"], |it| it["command"].to_string())).unwrap()
}

#[tokio::test]
async fn test_concurrent_streams_isolate_tool_state_when_peer_fails() {
    let (service, [primary, hosted]) = LiveService::new();
    let client = builder()
        .model("claude-test")
        .transport(service)
        .build()
        .unwrap();
    let own = local_shell("run_primary_shell");
    let mut one = client.respond(request("primary", vec![own]));
    let server = McpServer::new("hosted-search", "https://example.com/mcp");
    let tools = vec![local_shell("run_peer_shell"), server.into()];
    let mut other = client.respond(request("hosted", tools));

    primary.push(&begin(
        "primary-response",
        call_block("tool_use", "shared-call", "bash"),
    ));
    let mut seen = next(&mut one, 2).await;
    hosted.push(&begin(
        "hosted-response",
        call_block("server_tool_use", "shared-call", "web_search"),
    ));
    let mut peer = next(&mut other, 2).await;
    primary.push(&[input_delta(0, "{\"command\":")]);
    seen.extend(next(&mut one, 1).await);
    hosted.push(&[input_delta(0, "{\"query\":\"framework\"}")]);
    peer.extend(next(&mut other, 1).await);
    hosted.fail();
    let error = other.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.to_string().contains("Anthropic"));

    primary.push(&[
        input_delta(0, "\"pwd\"}"),
        close_block(0),
        delta_of_message("tool_use"),
        json!({"type": "message_stop"}),
    ]);
    let rest = collect(one).await;
    seen.extend(rest.updates.clone());
    let expected = [
        ("run_primary_shell", "shared-call", "{}"),
        ("", "shared-call", "{\"command\":"),
        ("", "shared-call", "\"pwd\"}"),
    ];
    assert_eq!(calls(&contents(&seen)), parts(expected));
    let answer = rest.contents();
    let call = answer[0].as_function_call().unwrap();
    assert_eq!(
        (answer.len(), call.name.as_str(), call.call_id.as_str()),
        (1, "run_primary_shell", "shared-call")
    );
    assert_eq!(Value::from(call.arguments_map()), json!({"command": "pwd"}));

    let peer = contents(&peer);
    let hosted = calls(&peer);
    assert_eq!(
        hosted[0],
        ("web_search".into(), "shared-call".into(), "{}".into())
    );
    assert_eq!(hosted[1].2, "{\"query\":\"framework\"}");
    let mut hosted = peer.iter().filter_map(Content::as_function_call);
    assert!(hosted.all(|call| call.informational_only && call.hosted));
}

/// Dropping the stream is how a program in Rust cancels it. The connection ends, and no error is made of it.
#[tokio::test]
async fn test_streaming_cancellation_after_local_call_is_not_wrapped() {
    let (service, [side]) = LiveService::new();
    let client = builder()
        .model("claude-test")
        .transport(service)
        .build()
        .unwrap();
    side.push(&begin(
        "cancelled-response",
        call_block("tool_use", "local-call", "local_tool"),
    ));
    let mut answer = client.respond(request("run", Vec::new()));
    next(&mut answer, 2).await;
    assert!(!side.is_dropped());
    drop(answer);
    assert!(side.is_dropped());
}

#[test]
fn test_concurrent_non_streaming_responses_keep_tool_aliases_request_local() {
    let answer = |command: &str| {
        let block = json!({
            "type": "tool_use", "id": "shared-call", "name": "bash", "input": {"command": command},
        });
        (
            StatusCode::OK,
            message(json!([block]), "tool_use").to_string(),
        )
    };
    let client = client_of(&Service::texts([answer("first"), answer("second")]));
    let ask = |name: &str| {
        let messages = vec![Message::user(name)];
        let request = ChatRequest::new(messages, with_tools(vec![local_shell(name)]));
        client.respond(whole(request)).finish()
    };
    let (first, second) = run(async { tokio::join!(ask("first_shell"), ask("second_shell")) });
    for (answer, name, command) in [
        (first, "first_shell", "first"),
        (second, "second_shell", "second"),
    ] {
        let contents = crate::answers::only_message(answer.unwrap());
        let call = contents[0].as_function_call().unwrap();
        assert_eq!(
            (contents.len(), call.name.as_str(), call.call_id.as_str()),
            (1, name, "shared-call")
        );
        assert_eq!(
            Value::from(call.arguments_map()),
            json!({"command": command})
        );
    }
}

#[test]
fn test_streaming_hosted_tool_pause_turn_continues() {
    let paused = [
        open_block(
            0,
            call_block("server_tool_use", "hosted-call", "local_tool"),
        ),
        input_delta(0, "{\"value\":"),
        input_delta(0, "\"a\"}"),
        close_block(0),
    ];
    let done = turn("final-response", &text_events(0, "done"), "end_turn");
    let service = Service::streams([turn("hosted-response", &paused, "pause_turn"), done]);
    let own = tool("local_tool", &["value"], |it| it["value"].to_string());
    let read = run(collect(
        client_of(&service).respond(request("run", vec![own])),
    ));
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let block = json!({
        "type": "server_tool_use", "id": "hosted-call", "name": "local_tool", "input": {"value": "a"},
    });
    let sent = &bodies[1]["messages"];
    assert_eq!(
        (&sent[0]["role"], &sent[1]["role"]),
        (&json!("user"), &json!("assistant"))
    );
    assert_eq!(
        (sent.as_array().unwrap().len(), &sent[1]["content"][0]),
        (2, &block)
    );

    let live = contents(&read.updates);
    let mut hosted = live.iter().filter_map(Content::as_function_call);
    assert!(hosted.all(|call| call.informational_only && call.hosted));
    let answer = read.answer();
    let all: Vec<_> = answer
        .messages
        .iter()
        .flat_map(|it| it.contents.clone())
        .collect();
    assert_eq!(calls(&all).len(), 1);
    let call = all[0].as_function_call().unwrap();
    assert_eq!(Value::from(call.arguments_map()), json!({"value": "a"}));
    assert_eq!(answer.finish_reason.as_ref().unwrap().as_str(), "stop");
    assert_eq!(answer.messages.last().unwrap().text(), "done");
    let replay = write(&[saved(&answer.messages[0])]).unwrap();
    assert_eq!(replay[0]["content"][0], block);
}

#[test]
fn test_non_streaming_hosted_tool_pause_turn_is_not_invalidated() {
    let block = json!({
        "type": "server_tool_use", "id": "hosted-call", "name": "local_tool", "input": {"value": "a"},
    });
    let answer = message(json!([block]), "pause_turn");
    let context = agent_framework_anthropic::response::AnswerContext::default();
    let answer = crate::answers::read(&answer, &context).unwrap();
    assert_eq!(
        answer.finish_reason.as_ref().unwrap().as_str(),
        "pause_turn"
    );
    let own = &answer.messages[0];
    assert!(
        own.contents[0]
            .as_function_call()
            .unwrap()
            .informational_only
    );
    assert_eq!(write(&[saved(own)]).unwrap()[0]["content"], json!([block]));
}
