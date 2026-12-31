//! One round after the other: the model calls a tool, the tool runs, the model answers.

use agent_framework_core::types::{
    ChatResponse, Content, ContinuationToken, FinishReason, JsonMap, Message, Role, UsageDetails,
};
use agent_framework_core::{ResponseFormat, Session, Tool};
use agent_framework_testkit::{
    FakeClient, Play, answer, contents, kinds, options, results, say, tool, update,
};
use serde_json::{Value, json};

use super::{arg, call, function_calls, processed};

fn test_function() -> Tool {
    tool("test_function", &["arg1"], processed)
}

fn one_call_then_done() -> FakeClient {
    let first = answer(vec![call("1", "test_function", "value1")]);
    FakeClient::new([first, say("done")])
}

fn roles(response: &ChatResponse) -> Vec<&Role> {
    response
        .messages
        .iter()
        .map(|message| &message.role)
        .collect()
}

#[tokio::test]
async fn test_base_client_with_function_calling() {
    let tool = test_function();
    let client = one_call_then_done();
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let response = play.whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    assert_eq!(
        roles(&response),
        [&Role::ASSISTANT, &Role::TOOL, &Role::ASSISTANT]
    );
    let calls = function_calls(&response.messages[..1]);
    assert_eq!(
        (calls[0].name.as_str(), calls[0].call_id.as_str()),
        ("test_function", "1")
    );
    assert_eq!(
        calls[0].arguments,
        Some(json!({"arg1": "value1"}).to_string().into())
    );
    assert_eq!(
        results(&response.messages[1..2]),
        [("1", "Processed value1")]
    );
    assert_eq!(response.messages[2].text(), "done");
}

fn lookup() -> Tool {
    let run = |arguments: &JsonMap| format!("found {}", arg(arguments, "value"));
    tool("lookup", &["value"], run)
}

fn look_up_a() -> Content {
    let arguments = JsonMap::from_iter([("value".to_owned(), json!("a"))]);
    Content::function_call("call-1", "lookup", arguments)
}

#[tokio::test]
async fn test_function_call_with_length_finish_reason_executes_and_continues() {
    let tool = lookup();
    let mut first = answer(vec![look_up_a()]);
    first.finish_reason = Some(FinishReason::LENGTH);
    let client = FakeClient::new([first, say("done")]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let response = play.whole().await.unwrap().response;
    assert_eq!((tool.call_count(), client.calls()), (1, 2));
    assert_eq!(
        roles(&response),
        [&Role::ASSISTANT, &Role::TOOL, &Role::ASSISTANT]
    );
    assert_eq!(results(&response.messages), [("call-1", "found a")]);
    assert_eq!(response.text(), "done");
}

#[tokio::test]
async fn test_streamed_function_call_with_length_finish_reason_executes_and_continues() {
    let tool = lookup();
    let mut first = update(vec![look_up_a()]);
    first.finish_reason = Some(FinishReason::LENGTH);
    let mut last = update(vec![Content::text("done")]);
    last.finish_reason = Some(FinishReason::STOP);
    let client = FakeClient::new([vec![first], vec![last]]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let played = play.stream().await;
    assert_eq!((tool.call_count(), client.calls()), (1, 2));
    assert_eq!(played.kinds(), ["function_call", "function_result", "text"]);
    assert_eq!(played.response().text(), "done");
}

#[tokio::test]
async fn test_base_client_with_function_calling_string_input() {
    let tool = test_function();
    let client = one_call_then_done();
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let play = play.request(|request| request.messages = vec![Message::from("hello")].into());
    let response = play.whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    assert_eq!(
        roles(&response),
        [&Role::ASSISTANT, &Role::TOOL, &Role::ASSISTANT]
    );
    assert_eq!(results(&response.messages), [("1", "Processed value1")]);
}

#[tokio::test]
async fn test_base_client_with_function_calling_resets() {
    let tool = test_function();
    let client = FakeClient::new([
        answer(vec![call("1", "test_function", "value1")]),
        answer(vec![call("2", "test_function", "value1")]),
        say("done"),
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let play = play.config(|config| config.limits.model_calls = 3);
    let response = play.whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 2);
    let (model, tools) = (&Role::ASSISTANT, &Role::TOOL);
    assert_eq!(roles(&response), [model, tools, model, tools, model]);
    let expected = [
        "function_call",
        "function_result",
        "function_call",
        "function_result",
        "text",
    ];
    assert_eq!(kinds(&response.messages), expected);
}

#[tokio::test]
async fn test_base_client_with_streaming_function_calling() {
    let tool = test_function();
    let client = FakeClient::new([
        vec![
            update(vec![Content::function_call(
                "1",
                "test_function",
                r#"{"arg1":"#,
            )]),
            update(vec![Content::function_call("1", "", r#""value1"}"#)]),
        ],
        vec![update(vec![Content::text("Processed value1")])],
    ]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let played = play.stream().await;
    // Two updates with the call, the result, and the last text.
    assert_eq!(played.updates.len(), 4);
    for update in &played.updates[..2] {
        assert_eq!(update.contents[0].as_function_call().unwrap().call_id, "1");
    }
    let result = played.updates[2].contents[0].as_function_result().unwrap();
    assert_eq!(result.call_id, "1");
    assert_eq!(played.updates[3].text(), "Processed value1");
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_base_client_executes_function_calls_across_multiple_response_messages() {
    let tool = test_function();
    let message = |id, value| Message::new(Role::ASSISTANT, vec![call(id, "test_function", value)]);
    let mut first = ChatResponse::new(vec![message("1", "v1"), message("2", "v2")]);
    first.conversation_id = Some("conv_after_first_call".to_owned());
    let mut last = say("done");
    last.conversation_id = Some("conv_after_second_call".to_owned());
    let client = FakeClient::new([first, last]);
    let mut options = options(std::slice::from_ref(&tool));
    options.conversation_id = Some("conv_initial".to_owned());
    let response = Play::new(&client, options).whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 2);
    let expected = [("1", "Processed v1"), ("2", "Processed v2")];
    assert_eq!(results(&response.messages), expected);
}

/// The tools of a scenario, and the calls of the model.
fn scenario(name: &str) -> (Vec<Tool>, Vec<Content>) {
    let free = tool("no_approval_func", &["arg1"], processed);
    let run = |arguments: &JsonMap| format!("Approved {}", arg(arguments, "arg1"));
    let guarded = tool("approval_func", &["arg1"], run).needs_approval();
    match name {
        "free" => (vec![free], vec![call("1", "no_approval_func", "value1")]),
        "guarded" => (vec![guarded], vec![call("1", "approval_func", "value1")]),
        _ => {
            let calls = vec![
                call("1", "no_approval_func", "value1"),
                call("2", "approval_func", "value2"),
            ];
            (vec![free, guarded], calls)
        }
    }
}

const REQUEST: &str = "function_approval_request";

#[tokio::test]
async fn test_function_invocation_scenarios() {
    for name in ["free", "guarded", "mixed"] {
        for conversation in ["none", "local", "service"] {
            for is_streamed in [false, true] {
                let case = format!("{name}, conversation {conversation}, streamed {is_streamed}");
                let (tools, calls) = scenario(name);
                let first = calls
                    .iter()
                    .map(|call| update(vec![call.clone()]))
                    .collect::<Vec<_>>();
                let client = if is_streamed {
                    FakeClient::new([first]).then(say("done"))
                } else {
                    FakeClient::new([answer(calls.clone()), say("done")])
                };
                let mut options = options(&tools);
                if conversation == "service" {
                    options.store = Some(true);
                    options.conversation_id = Some("test-thread-123".to_owned());
                }
                let mut play = Play::new(&client, options);
                if conversation == "local" {
                    play = play.session(&Session::new());
                }
                let played = play.run(is_streamed).await;
                let response = played.response();
                let ran: u32 = tools.iter().map(Tool::call_count).sum();
                if name == "free" {
                    assert_eq!(ran, 1, "{case}");
                    let expected = ["function_call", "function_result", "text"];
                    assert_eq!(kinds(&response.messages), expected, "{case}");
                    assert_eq!(
                        results(&response.messages),
                        [("1", "Processed value1")],
                        "{case}"
                    );
                    assert_eq!(response.messages[2].text(), "done", "{case}");
                    if is_streamed {
                        assert_eq!(played.kinds(), expected, "{case}");
                    }
                    continue;
                }
                // One call waits for a person, so no call of the batch runs.
                assert_eq!(ran, 0, "{case}");
                assert_eq!(response.messages.len(), 1, "{case}");
                let mut expected = vec!["function_call"; calls.len()];
                // The requests stand beside the calls, in the same message.
                // With a session, the call that needs no approval waits there and nobody is asked for it.
                let asked_for = if conversation == "local" {
                    1
                } else {
                    calls.len()
                };
                expected.extend(vec![REQUEST; asked_for]);
                assert_eq!(kinds(&response.messages), expected, "{case}");
                let requests = contents(&response.messages).into_iter();
                let requests = requests.filter_map(Content::as_approval_request);
                let asked =
                    requests.map(|request| request.function_call.as_function_call().unwrap());
                let asked: Vec<_> = asked.map(|call| call.name.as_str()).collect();
                assert_eq!(asked.last(), Some(&"approval_func"), "{case}");
                if is_streamed {
                    let last = played.updates.last().unwrap();
                    assert_eq!(played.updates.len(), calls.len() + 1, "{case}");
                    assert_eq!(last.contents.len(), asked_for, "{case}");
                    assert_eq!(played.kinds(), expected, "{case}");
                }
            }
        }
    }
}

#[tokio::test]
async fn test_callable_function_converted_to_tool() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        arg1: String,
    }
    let tool = Tool::new(
        "plain_function",
        "A plain function.",
        async |arguments: Arguments| format!("Plain {}", arguments.arg1),
    );
    let first = answer(vec![call("1", "plain_function", "value1")]);
    let client = FakeClient::new([first, say("done")]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let response = play.whole().await.unwrap().response;
    assert_eq!(tool.call_count(), 1);
    assert_eq!(results(&response.messages), [("1", "Plain value1")]);
}

#[tokio::test]
async fn test_function_result_appended_to_existing_assistant_message() {
    let client = one_call_then_done();
    let play = Play::new(&client, options(&[test_function()]));
    let response = play.whole().await.unwrap().response;
    assert!(response.messages.len() >= 2);
    let kinds = kinds(&response.messages);
    assert!(kinds.contains(&"function_call") && kinds.contains(&"function_result"));
}

#[tokio::test]
async fn test_streaming_function_calling_response_includes_reasoning_and_tool_results() {
    let run = |arguments: &JsonMap| format!("Found results for {}", arg(arguments, "query"));
    let search = tool("search", &["query"], run);
    let mut thought =
        Content::reasoning("Let me search for that").with_property("status", "completed");
    thought.as_reasoning_mut().unwrap().id = Some("rs_test123".to_owned());
    let call = Content::function_call("call_1", "search", r#"{"query": "test"}"#)
        .with_property("fc_id", "fc_test456");
    let client = FakeClient::new([
        vec![update(vec![thought]), update(vec![call])],
        vec![update(vec![Content::text("Here are the results")])],
    ]);
    let played = Play::new(&client, options(&[search])).stream().await;
    let messages = &played.response().messages;
    let expected = ["text_reasoning", "function_call", "function_result", "text"];
    assert_eq!(kinds(messages), expected);
    let thought = messages[0].contents[0].as_reasoning().unwrap();
    assert_eq!(thought.id.as_deref(), Some("rs_test123"));
}

#[tokio::test]
async fn test_whole_loop_finalization_preserves_per_turn_metadata_and_response_format() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Answer {
        reply: String,
    }
    let token = ContinuationToken(JsonMap::from_iter([("cursor".to_owned(), json!("next"))]));
    let tool = tool("echo", &["value"], |arguments| {
        arg(arguments, "value").to_owned()
    });
    let chances = |token: &str, value: f64| json!([{"token": token, "logprob": value}]);
    let (first_chances, last_chances) = (chances("First", -0.1), chances("Second", -0.2));
    let usage = |input: i64, output: i64| {
        let usage = UsageDetails::new().with("input_token_count", input);
        Content::usage(usage.with("output_token_count", output))
    };

    let first = Content::text("First").with_property("logprobs", first_chances.clone());
    let mut first = update(vec![first]);
    first.message_id = Some("first-message".to_owned());
    let mut second = update(vec![Content::function_call(
        "call-1",
        "echo",
        r#"{"value":"done"}"#,
    )]);
    second.message_id = Some("first-message".to_owned());
    let text =
        Content::text(r#"{"reply":"Second"}"#).with_property("logprobs", last_chances.clone());
    let mut last = update(vec![text, usage(5, 2)]);
    last.message_id = Some("last-message".to_owned());
    last.response_id = Some("response-2".to_owned());
    last.model = Some("test-model".to_owned());
    last.continuation_token = Some(token.clone());
    last.finish_reason = Some(FinishReason::STOP);
    last.additional_properties = Some(JsonMap::from_iter([("custom".to_owned(), json!("kept"))]));
    let mut counts = update(vec![usage(3, 1)]);
    counts.role = None;
    let client = FakeClient::new([vec![first, second, counts], vec![last]]);

    let mut options = options(std::slice::from_ref(&tool));
    options.response_format = Some(ResponseFormat::of::<Answer>());
    let played = Play::new(&client, options).stream().await;
    let response = played.response();
    assert_eq!((tool.call_count(), client.calls()), (1, 2));
    assert_eq!(client.requests()[0].messages.len(), 1);
    let texts = contents(&response.messages).into_iter();
    let texts = texts.filter(|content| content.as_text().is_some());
    let found: Vec<&Value> = texts
        .map(|text| &text.additional_properties["logprobs"])
        .collect();
    assert_eq!(found, [&first_chances, &last_chances]);
    assert_eq!(function_calls(&response.messages).len(), 1);
    assert_eq!(results(&response.messages), [("call-1", "done")]);
    assert_eq!(response.response_id.as_deref(), Some("response-2"));
    assert_eq!(response.model.as_deref(), Some("test-model"));
    assert_eq!(response.finish_reason, Some(FinishReason::STOP));
    assert_eq!(response.continuation_token.as_ref(), Some(&token));
    assert_eq!(response.additional_properties["custom"], "kept");
    let total = response.usage_details.as_ref().unwrap();
    assert_eq!(total.get("input_token_count"), Some(8));
    assert_eq!(total.get("output_token_count"), Some(3));
    assert_eq!(response.parse::<Answer>().unwrap().unwrap().reply, "Second");
}
