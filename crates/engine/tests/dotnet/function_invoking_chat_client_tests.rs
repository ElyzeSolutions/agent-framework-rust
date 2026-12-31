//! The tool loop of Microsoft.Extensions.AI, where only a .NET test covers the behavior.

use std::num::NonZero;

use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message, Role};
use agent_framework_core::{
    FinalReason, MiddlewareSet, Tool, ToolCall, ToolChoice, ToolContext, ToolError, ToolMode,
    from_fn,
};
use agent_framework_engine::{LoopConfig, RunEnd};
use agent_framework_testkit::{
    FakeClient, Play, Recorder, answer, contents, failing_tool, kinds, options, results, say, tool,
    update,
};
use serde_json::{Value, json};
use tracing::Level;

const NOT_FOUND: &str = "Error: Requested function \"UnknownFunc\" not found.";

fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, JsonMap::new())
}

fn gives(name: &str, text: &'static str) -> Tool {
    tool(name, &[], move |_| text.to_owned())
}

/// A tool that changes the tools of its run.
fn changes(name: &str, change: impl Fn(&ToolContext) + Send + Sync + 'static) -> Tool {
    let schema = json!({"type": "object"});
    Tool::with_schema(name, "", schema, move |_: JsonMap, context: ToolContext| {
        change(&context);
        std::future::ready("FunctionA result")
    })
}

/// `FunctionA` replaces `FunctionB`, and the model calls both, one after the other.
async fn after_change(new: Tool, is_streamed: bool) -> (Tool, FakeClient, ChatResponse) {
    let original = gives("FunctionB", "Original FunctionB result");
    let first = changes("FunctionA", move |context| {
        context.tools.remove(&["FunctionB"]);
        context.tools.add(std::slice::from_ref(&new)).unwrap();
    });
    let client = FakeClient::new([
        answer(vec![call("callId1", "FunctionA")]),
        answer(vec![call("callId2", "FunctionB")]),
        say("Done"),
    ]);
    let play = Play::new(&client, options(&[first, original.clone()]));
    let play = play.config(|config| config.limits.model_calls = 10);
    let response = play.run(is_streamed).await.response().clone();
    (original, client, response)
}

#[test]
fn ctor_has_expected_defaults() {
    let config = LoopConfig::default();
    assert!(config.is_enabled);
    assert!(!config.shows_errors_to_model && !config.stops_on_unknown_tool);
    assert_eq!(
        (config.limits.model_calls, config.limits.failed_batches),
        (40, 3)
    );
    assert_eq!((config.limits.tool_calls, config.limits.time), (None, None));
    assert_eq!(config.host_tools.len(), 0);
    // This default is the one of Python. In .NET it is off.
    assert!(config.is_parallel);
}

/// .NET gives the error to the caller at the end. Python and Rust ask the model one last time without tools.
#[tokio::test]
async fn continues_with_failing_calls_until_maximum_consecutive_errors() {
    let rounds: [&[bool]; 5] = [
        &[true, false],
        &[false, false, false],
        &[false, true, false],
        &[true, true, true],
        &[true, true],
    ];
    for is_parallel in [false, true] {
        for is_streamed in [false, true] {
            let mut number = 0;
            let answers = rounds.map(|round| {
                let calls = round.iter().map(|fails| {
                    number += 1;
                    call(&number.to_string(), if *fails { "Fails" } else { "Works" })
                });
                answer(calls.collect())
            });
            let client = FakeClient::new(answers).with_final(say("last"));
            let tools = [gives("Works", "ok"), failing_tool("Fails", "no")];
            let play = Play::new(&client, options(&tools)).config(|config| {
                config.is_parallel = is_parallel;
                config.limits.model_calls = 40;
                config.limits.failed_batches = 3;
            });
            let played = play.run(is_streamed).await;
            assert_eq!(client.calls(), 6, "a good round starts the count again");
            assert_eq!(results(&played.response().messages).len(), 13);
            let end = played.end.unwrap().end;
            assert_eq!(end, RunEnd::Limited(FinalReason::Errors));
        }
    }
}

#[tokio::test]
async fn last_iteration_does_not_modify_original_options() {
    let original = gives("Func1", "Result");
    let options = options(std::slice::from_ref(&original));
    let client = FakeClient::new([answer(vec![call("callId1", "Func1")])]).with_final(say("last"));
    let play = Play::new(&client, options.clone());
    let play = play.config(|config| config.limits.model_calls = 1);
    play.whole().await.unwrap();
    let last = &client.requests()[1].options;
    assert_eq!(last.tool_choice.as_ref().unwrap().mode(), ToolMode::None);
    assert_eq!(options.tool_choice, Some(ToolChoice::AUTO));
    assert_eq!(options.tools.len(), 1);
    assert!(options.tools[0].is_same(&original));
}

#[tokio::test]
async fn terminate_on_unknown_calls_controls_behavior_for_unknown_functions() {
    for stops in [false, true] {
        for is_streamed in [false, true] {
            let known = gives("KnownFunc", "Known: 2");
            let calls = vec![call("callId1", "UnknownFunc"), call("callId2", "KnownFunc")];
            let client = FakeClient::new([answer(calls), say("done")]);
            let play = Play::new(&client, options(std::slice::from_ref(&known)));
            let play = play.config(|config| config.stops_on_unknown_tool = stops);
            let played = play.run(is_streamed).await;
            if stops {
                // .NET ends without an error here. Python and Rust tell the caller.
                assert!(played.end.unwrap_err().to_string().contains("UnknownFunc"));
                assert_eq!((known.call_count(), client.calls()), (0, 1));
            } else {
                let expected = [("callId1", NOT_FOUND), ("callId2", "Known: 2")];
                assert_eq!(results(&played.response().messages), expected);
                assert_eq!(client.calls(), 2);
            }
        }
    }
}

#[tokio::test]
async fn requests_with_only_function_declarations_terminates_regardless_of_terminate_on_unknown_calls()
 {
    for stops in [false, true] {
        for is_streamed in [false, true] {
            let host = Tool::declaration("DefOnly", "", json!({"type": "object"}));
            let calls = answer(vec![call("callId1", "DefOnly")]);
            let client = FakeClient::new([calls, say("world")]);
            let play = Play::new(&client, options(&[host]));
            let play = play.config(|config| config.stops_on_unknown_tool = stops);
            let played = play.run(is_streamed).await;
            assert_eq!(kinds(&played.response().messages), ["function_call"]);
            assert_eq!(client.calls(), 1);
        }
    }
}

#[tokio::test]
async fn respects_chat_options_tools_modifications_by_function_tool_remove_tool() {
    for is_streamed in [false, true] {
        let removed = gives("FunctionB", "FunctionB result");
        let first = changes("FunctionA", |context| {
            context.tools.remove(&["FunctionB"]);
        });
        let client = FakeClient::new([
            answer(vec![call("callId1", "FunctionA")]),
            answer(vec![call("callId2", "FunctionB")]),
            say("Done"),
        ]);
        let play = Play::new(&client, options(&[first, removed.clone()]));
        let play = play.config(|config| config.limits.model_calls = 10);
        let played = play.run(is_streamed).await;
        let results = results(&played.response().messages);
        assert!(results[1].1.contains("FunctionB") && results[1].1.contains("not found"));
        assert_eq!((removed.call_count(), client.calls()), (0, 3));
    }
}

#[tokio::test]
async fn respects_chat_options_tools_modifications_by_function_tool_replace_tool() {
    for is_streamed in [false, true] {
        let new = gives("FunctionB", "Replacement FunctionB result");
        let (original, client, response) = after_change(new, is_streamed).await;
        let expected = ("callId2", "Replacement FunctionB result");
        assert_eq!(results(&response.messages)[1], expected);
        assert_eq!((original.call_count(), client.calls()), (0, 3));
    }
}

#[tokio::test]
async fn respects_chat_options_tools_modifications_by_function_tool_replace_with_approval_required_tool()
 {
    for is_streamed in [false, true] {
        let new = gives("FunctionB", "Replacement FunctionB result").needs_approval();
        let (original, client, response) = after_change(new.clone(), is_streamed).await;
        let all = contents(&response.messages);
        let mut requests = all
            .iter()
            .filter_map(|content| content.as_approval_request());
        let request = requests.next().unwrap();
        let call = request.function_call.as_function_call().unwrap();
        assert_eq!(call.name, "FunctionB");
        assert_eq!((original.call_count(), new.call_count()), (0, 0));
        assert_eq!(client.calls(), 2);
    }
}

/// The service ran a call itself. .NET marks this call. In Python and Rust the result of the service closes it.
#[tokio::test]
async fn server_handled_function_calls_marked_as_informational_only() {
    for is_streamed in [false, true] {
        let local = gives("Func1", "Result 1");
        let mut reply = answer(vec![call("callId1", "Func1")]);
        let result = Content::function_result("callId1", "Server Result");
        reply.messages.push(Message::tool(vec![result]));
        let client = FakeClient::new([reply]);
        let play = Play::new(&client, options(std::slice::from_ref(&local)));
        let played = play.run(is_streamed).await;
        let messages = &played.response().messages;
        assert_eq!((local.call_count(), client.calls()), (0, 1));
        assert_eq!(kinds(messages), ["function_call", "function_result"]);
        assert_eq!(results(messages), [("callId1", "Server Result")]);
    }
}

#[tokio::test]
async fn server_handled_function_calls_mixed_with_local_calls() {
    for is_streamed in [false, true] {
        let (first, second) = (gives("Func1", "Local 1"), gives("Func2", "Local 2"));
        let mut reply = answer(vec![call("callId1", "Func1"), call("callId2", "Func2")]);
        let result = Content::function_result("callId1", "Server Result 1");
        reply.messages.push(Message::tool(vec![result]));
        let client = FakeClient::new([reply, say("done")]);
        let play = Play::new(&client, options(&[first.clone(), second.clone()]));
        let played = play.run(is_streamed).await;
        assert_eq!((first.call_count(), second.call_count()), (0, 1));
        let expected = [("callId1", "Server Result 1"), ("callId2", "Local 2")];
        assert_eq!(results(&played.response().messages), expected);
    }
}

#[tokio::test]
async fn informational_only_processes_mixed_function_calls() {
    for is_streamed in [false, true] {
        let (first, second) = (gives("Func1", "Result 1"), gives("Func2", "Result 2"));
        let mut known = call("callId2", "Func2");
        known.as_function_call_mut().unwrap().informational_only = true;
        let client = FakeClient::new([answer(vec![call("callId1", "Func1"), known]), say("done")]);
        let play = Play::new(&client, options(&[first.clone(), second.clone()]));
        let played = play.run(is_streamed).await;
        assert_eq!((first.call_count(), second.call_count()), (1, 0));
        let expected = [("callId1", "Result 1")];
        assert_eq!(results(&played.response().messages), expected);
    }
}

#[tokio::test]
async fn keeps_function_calling_content() {
    for is_streamed in [false, true] {
        let schema = json!({"type": "object"});
        let nothing = Tool::with_schema("VoidReturn", "", schema, async |_: JsonMap, _| ());
        let tools = [
            gives("Func1", "Result 1"),
            gives("Func2", "Result 2"),
            nothing,
        ];
        let texts = |parts: [&str; 2], call: Content| {
            answer(vec![Content::text(parts[0]), call, Content::text(parts[1])])
        };
        let client = FakeClient::new([
            texts(["extra", "stuff"], call("callId1", "Func1")),
            answer(vec![call("callId2", "Func2")]),
            answer(vec![call("callId3", "VoidReturn"), Content::text("more")]),
            say("world"),
        ]);
        let play = Play::new(&client, options(&tools));
        let play = play.config(|config| config.limits.model_calls = 10);
        let played = play.run(is_streamed).await;
        let messages = &played.response().messages;
        let expected = [
            "text",
            "function_call",
            "text",
            "function_result",
            "function_call",
            "function_result",
            "function_call",
            "text",
            "function_result",
            "text",
        ];
        assert_eq!(kinds(messages), expected);
        let ids: Vec<&str> = results(messages).iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, ["callId1", "callId2", "callId3"]);
    }
}

#[tokio::test]
async fn supports_consecutive_streaming_updates_with_function_calls() {
    let func = tool("Func1", &["text"], |arguments| {
        format!("Result for {}", arguments["text"].as_str().unwrap())
    });
    let part = |id: &str, input: &str| {
        let arguments = json!({"text": input}).to_string();
        let mut part = update(vec![Content::function_call(id, "Func1", arguments)]);
        part.role = None;
        part.message_id = Some("message".to_owned());
        part
    };
    let calls = vec![part("callId1", "Input 1"), part("callId2", "Input 2")];
    let client = FakeClient::new([calls, vec![update(vec![Content::text("OK bye")])]]);
    let played = Play::new(&client, options(&[func])).stream().await;
    let messages = &played.response().messages;
    let roles: Vec<&Role> = messages.iter().map(|message| &message.role).collect();
    assert_eq!(roles, [&Role::ASSISTANT, &Role::TOOL, &Role::ASSISTANT]);
    let inputs: Vec<Value> = messages[0]
        .contents
        .iter()
        .filter_map(|content| Some(content.as_function_call()?.arguments_map()["text"].clone()))
        .collect();
    assert_eq!(inputs, [json!("Input 1"), json!("Input 2")]);
    let expected = [
        ("callId1", "Result for Input 1"),
        ("callId2", "Result for Input 2"),
    ];
    assert_eq!(results(messages), expected);
    assert_eq!(messages[2].text(), "OK bye");
}

#[tokio::test]
async fn function_returning_function_result_content_with_mismatched_call_id_wraps_it() {
    for is_streamed in [false, true] {
        let wrong = from_fn(|call: &mut ToolCall, _| {
            let result = Content::function_result("differentCallId", "Result from function");
            call.output = Some(vec![result]);
            Box::pin(std::future::ready(Ok::<(), ToolError>(())))
        });
        let client = FakeClient::new([answer(vec![call("callId1", "Func1")]), say("done")]);
        let play = Play::new(&client, options(&[gives("Func1", "Result 1")]));
        let play = play.config(|config| config.limits.tool_calls = NonZero::new(5));
        let play = play.middleware(MiddlewareSet::new().with_tool(wrong));
        let played = play.run(is_streamed).await;
        let messages = &played.response().messages;
        assert_eq!(messages[1].contents.len(), 1);
        let outer = messages[1].contents[0].as_function_result().unwrap();
        assert_eq!(outer.call_id, "callId1");
        let inner = outer.items.as_ref().unwrap()[0]
            .as_function_result()
            .unwrap();
        assert_eq!(
            (inner.call_id.as_str(), inner.text()),
            ("differentCallId", "Result from function")
        );
    }
}

/// .NET has the arguments and the result at the level trace. Python and Rust have them at the level debug, and only with the switch
/// for private data.
#[tokio::test]
async fn function_invocations_logged() {
    for is_sensitive in [false, true] {
        for is_streamed in [false, true] {
            let recording = Recorder::start();
            let switch = if is_sensitive { "true" } else { "false" };
            let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
            let telemetry = telemetry.unwrap();
            let mut arguments = JsonMap::new();
            arguments.insert("arg1".to_owned(), json!("value1"));
            let call = Content::function_call("callId1", "Func1", arguments);
            let client = FakeClient::new([answer(vec![call]), say("world")]);
            let play = Play::new(&client, options(&[gives("Func1", "Result 1")]));
            let play = play.request(move |request| {
                request.values = std::mem::take(&mut request.values).with(telemetry);
            });
            play.run(is_streamed).await;

            let info = recording.texts(Level::INFO);
            assert_eq!(info, ["Function name: Func1", "Function Func1 succeeded."]);
            let details = recording.texts(Level::DEBUG).join(" ");
            assert_eq!(details.contains("value1"), is_sensitive);
            assert_eq!(details.contains("Result 1"), is_sensitive);
        }
    }
}
