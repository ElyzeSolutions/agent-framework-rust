//! Approvals of Microsoft.Extensions.AI, where only a .NET test covers the behavior.
//!
//! .NET needs no session: an answer in the input is enough. In Rust the session must hold the request, so the tests with an answer
//! put it there.

use agent_framework_core::types::{Content, JsonMap, McpCall, McpResult, Message, Role};
use agent_framework_core::{Session, Tool, keys};
use agent_framework_testkit::{
    FakeClient, Play, Played, answer, contents, options, results, say, tool,
};
use serde_json::{Value, json};

const REFUSED: &str = "Error: Tool call invocation was rejected by user.";

/// `Func1` answers `Result 1`.
fn func1() -> Tool {
    tool("Func1", &[], |_| "Result 1".to_owned())
}

/// `Func2` answers with its number.
fn func2() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"i": {"type": "integer"}},
        "required": ["i"],
    });
    Tool::with_schema("Func2", "", schema, |arguments: JsonMap, _| {
        std::future::ready(format!("Result 2: {}", arguments["i"]))
    })
}

fn call(call_id: &str, name: &str, arguments: Value) -> Content {
    let arguments: JsonMap = serde_json::from_value(arguments).unwrap();
    let mut call = Content::function_call(call_id, name, arguments);
    call.as_function_call_mut().unwrap().id = Some(format!("own_{call_id}"));
    call
}

fn call1() -> Content {
    call("callId1", "Func1", json!({}))
}

fn call2(i: i64) -> Content {
    call("callId2", "Func2", json!({"i": i}))
}

fn request(call: Content) -> Content {
    let id = call.as_function_call().unwrap().id.clone().unwrap();
    Content::approval_request(id, call)
}

fn yes(request: &Content) -> Content {
    request.to_approval_response(true).unwrap()
}

fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

/// A session that waits for a decision about these requests.
fn waits_for(requests: &[Content]) -> Session {
    let session = Session::new();
    let requests: Vec<_> = requests.iter().map(Content::to_json).collect();
    let record = json!({"pending_approval_requests": requests});
    session.set(keys::APPROVALS, record);
    session
}

/// The `call_id` of each approval request.
fn asked(played: &Played) -> Vec<String> {
    let requests = requests(played);
    let calls = requests.iter().map(|request| {
        let request = request.as_approval_request().unwrap();
        let call = request.function_call.as_function_call();
        call.map_or_else(|| request.id.clone(), |call| call.call_id.clone())
    });
    calls.collect()
}

fn requests(played: &Played) -> Vec<Content> {
    let contents = contents(&played.response().messages).into_iter();
    let requests = contents.filter(|content| content.as_approval_request().is_some());
    requests.cloned().collect()
}

/// The messages in a request to the model.
fn sent(client: &FakeClient, number: usize) -> Vec<Message> {
    let requests = client.requests();
    requests[number].messages.visible().cloned().collect()
}

/// One line for each message: the names of the calls, and the texts of the results and of the text parts.
fn lines(messages: &[Message]) -> Vec<String> {
    let line = |message: &Message| {
        let parts = message.contents.iter().map(|content| {
            if let Some(call) = content.as_function_call() {
                format!("{}()", call.call_id)
            } else if let Some(result) = content.as_function_result() {
                format!("{}={}", result.call_id, result.text())
            } else if let Some(text) = content.as_text_content() {
                text.text.clone()
            } else {
                content.type_name().to_owned()
            }
        });
        let parts: Vec<_> = parts.collect();
        format!("{}: {}", message.role.as_str(), parts.join(" "))
    };
    messages.iter().map(line).collect()
}

#[tokio::test]
async fn all_function_calls_replaced_with_approvals_when_any_require_approval_async() {
    for is_streamed in [false, true] {
        let (one, two) = (func1().needs_approval(), func2());
        let client = FakeClient::new([answer(vec![call1(), call2(42)])]);
        let play = Play::new(&client, options(&[one.clone(), two.clone()]));
        let played = play.run(is_streamed).await;
        assert_eq!(asked(&played), ["callId1", "callId2"]);
        assert_eq!((one.call_count(), two.call_count()), (0, 0));
        assert_eq!(client.calls(), 1);
    }
}

#[tokio::test]
async fn all_function_calls_replaced_with_approvals_when_any_request_or_additional_require_approval_async()
 {
    for is_streamed in [false, true] {
        for is_additional_guarded in [true, false] {
            let (mut own, mut additional) = (func2(), func1());
            if is_additional_guarded {
                additional = additional.needs_approval();
            } else {
                own = own.needs_approval();
            }
            let client = FakeClient::new([answer(vec![call1(), call2(42)])]);
            let play = Play::new(&client, options(std::slice::from_ref(&own)));
            let host_tool = additional.clone();
            let play = play.config(|config| config.host_tools.push(host_tool));
            let played = play.run(is_streamed).await;
            assert_eq!((own.call_count(), additional.call_count()), (0, 0));
            let messages = &played.response().messages;
            assert_eq!(results(messages), []);
            if is_additional_guarded {
                assert_eq!(asked(&played), ["callId1", "callId2"]);
            } else {
                assert_eq!(asked(&played), ["callId2"]);
                let contents = contents(messages);
                let mut waiting = contents.iter().filter(|content| {
                    content.user_input_request && content.as_function_call().is_some()
                });
                let call = waiting.next().unwrap().as_function_call().unwrap();
                assert_eq!(call.call_id, "callId1");
            }
        }
    }
}

/// .NET marks the request for the unknown call as one that needs no person. Python and Rust have no such mark: the caller gets a
/// request for it, and after a yes the model reads that there is no such tool.
#[tokio::test]
async fn requires_confirmation_is_false_for_function_call_with_no_matching_tool_when_peer_requires_approval_async()
 {
    for is_streamed in [false, true] {
        let one = func1().needs_approval();
        let client = FakeClient::new([
            answer(vec![call1(), call("callId2", "Unknown", json!({}))]),
            say("world"),
        ]);
        let session = Session::new();
        let options = options(std::slice::from_ref(&one));
        let play = Play::new(&client, options.clone()).session(&session);
        let first = play.run(is_streamed).await;
        assert_eq!(asked(&first), ["callId1", "callId2"]);
        let answers = requests(&first).iter().map(yes).collect();
        let play = Play::new(&client, options).session(&session);
        let last = play.messages(vec![user(answers)]).run(is_streamed).await;
        assert_eq!(one.call_count(), 1);
        let results = results(&last.response().messages);
        assert_eq!(results[0], ("callId1", "Result 1"));
        let unknown = "Error: Requested function \"Unknown\" not found.";
        assert_eq!(results[1], ("callId2", unknown));
    }
}

#[tokio::test]
async fn approved_approval_responses_from_separate_fcc_messages_are_executed_async() {
    for is_streamed in [false, true] {
        let tools = [func1().needs_approval(), func2()];
        let (one, two) = (request(call1()), request(call2(42)));
        let session = waits_for(&[one.clone(), two.clone()]);
        let client = FakeClient::new([say("world")]);
        let messages = vec![
            Message::user("hello"),
            assistant(vec![one.clone()]),
            assistant(vec![two.clone()]),
            user(vec![yes(&one)]),
            user(vec![yes(&two)]),
        ];
        let play = Play::new(&client, options(&tools)).session(&session);
        let played = play.messages(messages).run(is_streamed).await;
        assert_eq!(played.response().text(), "world");
        let expected = [
            "user: hello",
            "assistant: callId1()",
            "assistant: callId2()",
            "tool: callId1=Result 1",
            "tool: callId2=Result 2: 42",
        ];
        assert_eq!(lines(&sent(&client, 0)), expected);
    }
}

#[tokio::test]
async fn approved_inputs_are_executed_and_function_results_are_converted_async() {
    for is_streamed in [false, true] {
        let tools = [func1(), func2().needs_approval()];
        let (one, two) = (request(call1()), request(call2(42)));
        let session = waits_for(&[one.clone(), two.clone()]);
        let mut again = call2(3);
        again.as_function_call_mut().unwrap().id = Some("own_again".to_owned());
        let client = FakeClient::new([answer(vec![again])]);
        let messages = vec![
            Message::user("hello"),
            assistant(vec![one.clone(), two.clone()]),
            user(vec![yes(&one), yes(&two)]),
        ];
        let play = Play::new(&client, options(&tools)).session(&session);
        let played = play.messages(messages).run(is_streamed).await;
        let expected = [
            "user: hello",
            "assistant: callId1() callId2()",
            "tool: callId1=Result 1 callId2=Result 2: 42",
        ];
        assert_eq!(lines(&sent(&client, 0)), expected);
        let expected = [("callId1", "Result 1"), ("callId2", "Result 2: 42")];
        assert_eq!(results(&played.response().messages), expected);

        // The same `call_id` is a new call. The old yes does not approve it.
        assert_eq!(asked(&played), ["callId2"]);
        let new = requests(&played).remove(0);
        let new = new.as_approval_request().unwrap();
        let arguments = new.function_call.as_function_call().unwrap();
        assert_eq!(json!(arguments.arguments_map()), json!({"i": 3}));
        let client = FakeClient::new([say("nothing new")]);
        let play = Play::new(&client, options(&tools)).session(&session);
        let input = vec![user(vec![yes(&two)])];
        assert!(play.messages(input).run(is_streamed).await.end.is_ok());
        assert_eq!(tools[1].call_count(), 1);
    }
}

#[tokio::test]
async fn already_executed_approvals_are_ignored_async() {
    for is_streamed in [false, true] {
        let tools = [func1(), func2().needs_approval()];
        let (one, two) = (request(call1()), request(call2(42)));
        let three = request(call("callId3", "Func1", json!({})));
        let session = waits_for(std::slice::from_ref(&three));
        let client = FakeClient::new([say("World")]);
        let messages = vec![
            Message::user("hello"),
            assistant(vec![one.clone(), two.clone()]),
            user(vec![yes(&one), yes(&two)]),
            assistant(vec![call1(), call2(42)]),
            Message::tool(vec![
                Content::function_result("callId1", "Result 1"),
                Content::function_result("callId2", "Result 2: 42"),
            ]),
            assistant(vec![three.clone()]),
            user(vec![yes(&three)]),
        ];
        let play = Play::new(&client, options(&tools)).session(&session);
        let played = play.messages(messages).run(is_streamed).await;
        let expected = [
            "user: hello",
            "assistant: callId1() callId2()",
            "tool: callId1=Result 1 callId2=Result 2: 42",
            "assistant: callId3()",
            "tool: callId3=Result 1",
        ];
        assert_eq!(lines(&sent(&client, 0)), expected);
        let response = played.response();
        assert_eq!(results(&response.messages), [("callId3", "Result 1")]);
        assert_eq!(response.text(), "World");
        assert_eq!((tools[0].call_count(), tools[1].call_count()), (1, 0));
    }
}

#[tokio::test]
async fn mixed_approval_required_tools_with_non_approval_requiring_function_call_async() {
    for is_streamed in [false, true] {
        let tools = [func1().needs_approval(), func2()];
        let client = FakeClient::new([answer(vec![call2(42)]), say("World again")]);
        let play = Play::new(&client, options(&tools));
        let input = vec![Message::user("hello")];
        let played = play.messages(input).run(is_streamed).await;
        assert_eq!(asked(&played).len(), 0);
        let expected = [
            "user: hello",
            "assistant: callId2()",
            "tool: callId2=Result 2: 42",
        ];
        assert_eq!(lines(&sent(&client, 0)), expected[..1]);
        assert_eq!(lines(&sent(&client, 1)), expected);
        let mut whole = expected[1..].to_vec();
        whole.push("assistant: World again");
        assert_eq!(lines(&played.response().messages), whole);
        if is_streamed {
            assert_eq!(played.kinds(), ["function_call", "function_result", "text"]);
        }
    }
}

#[tokio::test]
async fn function_call_content_is_not_passed_to_downstream_service_with_service_threads_async() {
    for is_streamed in [false, true] {
        let tools = [func1().needs_approval(), func2()];
        let (one, two) = (request(call1()), request(call2(42)));
        let session = waits_for(&[one.clone(), two.clone()]);
        let client = FakeClient::new([say("world")]);
        let mut options = options(&tools);
        options.conversation_id = Some("test-conversation".to_owned());
        let play = Play::new(&client, options).session(&session);
        let input = vec![user(vec![yes(&one), yes(&two)])];
        let played = play.messages(input).run(is_streamed).await;
        assert_eq!(played.response().text(), "world");
        let request = &client.requests()[0];
        let id = request.options.conversation_id.as_deref();
        assert_eq!(id, Some("test-conversation"));
        let expected = ["tool: callId1=Result 1 callId2=Result 2: 42"];
        assert_eq!(lines(&sent(&client, 0)), expected);
    }
}

/// A request of the service for a tool of its own MCP server.
fn mcp_request() -> Content {
    let call = McpCall {
        call_id: "callId2".to_owned(),
        tool_name: "McpCall".to_owned(),
        server_name: Some("myServer".to_owned()),
        ..McpCall::default()
    };
    Content::approval_request("callId2", call)
}

fn guarded() -> Tool {
    tool("Func", &[], |_| "Result 1".to_owned()).needs_approval()
}

fn func_request() -> Content {
    request(call("callId1", "Func", json!({})))
}

#[tokio::test]
async fn function_call_replaced_with_approval_mixed_with_mcp_approval_async() {
    for is_streamed in [false, true] {
        let tool = guarded();
        let func = call("callId1", "Func", json!({}));
        let client = FakeClient::new([answer(vec![func, mcp_request()])]);
        let play = Play::new(&client, options(std::slice::from_ref(&tool)));
        let played = play.session(&Session::new()).run(is_streamed).await;
        let requests = requests(&played);
        assert_eq!(requests.len(), 2);
        let (hosted, own): (Vec<_>, Vec<_>) = requests
            .iter()
            .filter_map(Content::as_approval_request)
            .partition(|request| request.function_call.as_function_call().is_none());
        assert_eq!((hosted.len(), own.len()), (1, 1));
        assert_eq!(own[0].id, "own_callId1");
        let hosted = hosted[0];
        let expected = mcp_request();
        let expected = expected.as_approval_request().unwrap();
        assert_eq!(
            (&hosted.id, &hosted.function_call),
            (&expected.id, &expected.function_call)
        );
        assert_eq!(tool.call_count(), 0);
    }
}

/// The caller answers both requests in one message.
async fn answers_both(approves_func: bool, approves_mcp: bool, is_streamed: bool) {
    let tool = guarded();
    let (func, mcp) = (func_request(), mcp_request());
    let session = waits_for(&[func.clone(), mcp.clone()]);
    let mut parts = vec![Content::text("world")];
    if approves_mcp {
        let result = McpResult {
            call_id: "callId2".to_owned(),
            ..McpResult::default()
        };
        parts.insert(0, result.into());
    }
    let client = FakeClient::new([answer(parts)]);
    let answers = vec![
        func.to_approval_response(approves_func).unwrap(),
        mcp.to_approval_response(approves_mcp).unwrap(),
    ];
    let messages = vec![
        Message::user("hello"),
        assistant(vec![func, mcp.clone()]),
        user(answers),
    ];
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let play = play.session(&session).messages(messages);
    let played = play.run(is_streamed).await;
    let response = played.response();
    let text = if approves_func { "Result 1" } else { REFUSED };
    assert_eq!(results(&response.messages), [("callId1", text)]);
    assert_eq!(response.text(), "world");
    assert_eq!(tool.call_count(), u32::from(approves_func));

    // The result stands behind its call, and the provider gets its request and the answer to it.
    let sent = sent(&client, 0);
    let text = format!("tool: callId1={text}");
    let expected = [
        "user: hello",
        "assistant: callId1() function_approval_request",
        &text,
        "user: function_approval_response",
    ];
    assert_eq!(lines(&sent), expected);
    let contents = contents(&sent);
    let mut answers = contents
        .iter()
        .filter_map(|content| content.as_approval_response());
    let own = answers.next().unwrap();
    assert_eq!((own.id.as_str(), own.approved), ("callId2", approves_mcp));
    let asked = mcp.as_approval_request().unwrap();
    assert_eq!(own.function_call.as_deref(), Some(&*asked.function_call));
    assert_eq!(answers.count(), 0);
}

#[tokio::test]
async fn approved_approval_response_is_executed_mixed_with_mcp_approval_async() {
    for is_streamed in [false, true] {
        answers_both(true, true, is_streamed).await;
    }
}

#[tokio::test]
async fn rejected_approval_responses_mixed_with_mcp_approval_async() {
    for is_streamed in [false, true] {
        for (approves_func, approves_mcp) in [(true, false), (false, true), (false, false)] {
            answers_both(approves_func, approves_mcp, is_streamed).await;
        }
    }
}
