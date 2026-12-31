//! Tools of the client run here, and tools of the server run there.

use agent_framework_core::Tool;
use agent_framework_core::types::Error;
use agent_framework_testkit::tool;

use super::*;

fn with_tools(tools: &[&Tool]) -> ChatOptions {
    ChatOptions {
        tools: tools.iter().map(|tool| (*tool).clone()).collect(),
        ..ChatOptions::default()
    }
}

fn starts(id: &str, name: &str) -> Value {
    json!({"type": "TOOL_CALL_START", "toolCallId": id, "toolName": name})
}

fn arguments(id: &str, delta: &str) -> Value {
    json!({"type": "TOOL_CALL_ARGS", "toolCallId": id, "delta": delta})
}

fn ends(id: &str) -> Value {
    json!({"type": "TOOL_CALL_END", "toolCallId": id})
}

/// The first answer has these events, and the second one says "done".
fn then_done(events: &[Value]) -> FakeTransport {
    let done = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "msg_1", "delta": "done"});
    FakeTransport::new()
        .reply(sends(&in_events(events)))
        .reply(sends(&in_events(&[done])))
}

fn write_value() -> Tool {
    tool("write_value", &["value"], |arguments| {
        text(&arguments["value"])
    })
}

fn calls_in(messages: &Value) -> Value {
    of_type(&contents_in(messages), "function_call")
}

fn is_taken_back(error: &Error) {
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
    assert!(error.message().contains("partial output"));
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_tool_handling() {
        let transport = server(&in_events(&[]));
        let test_tool = Tool::with_schema(
            "test_tool",
            "Test tool.",
            json!({"type": "object", "properties": {"param": {"type": "string"}}}),
            async |_: JsonMap, _| "result",
        );
        let question = asks(&client(transport.clone())).options(with_tools(&[&test_tool]));
        question.ask(Caller::Client).await.unwrap();
        let tools = transport.bodies()[0]["tools"].clone();
        assert_eq!(len(&tools), 1);
        assert_eq!(tools[0]["name"], "test_tool");
        assert_eq!(tools[0]["description"], "Test tool.");
        assert!(is_filled(&tools[0]["parameters"]));
    }

    #[tokio::test]
    async fn test_server_tool_calls_are_marked_hosted() {
        let events = [
            starts("call_1", "get_time_zone"),
            arguments("call_1", r#"{"location": "Seattle"}"#),
        ];
        let question = asks(&client(server(&in_events(&events))));
        for caller in CALLERS {
            let (updates, _) = question.ask(caller).await.unwrap();
            let calls = calls_in(&updates);
            assert!(is_filled(&calls));
            assert_eq!(calls[0]["name"], "get_time_zone");
            assert_eq!(calls[0]["hosted"], true);
        }
    }

    #[tokio::test]
    async fn test_server_tool_calls_not_executed_locally() {
        let client_tool = tool("client_tool", &[], |_| "client".to_owned());
        let events = [
            starts("call_1", "get_time_zone"),
            arguments("call_1", r#"{"location": "Seattle"}"#),
        ];
        let transport = server(&in_events(&events));
        let question = asks(&client(transport.clone())).options(with_tools(&[&client_tool]));
        let (_, answer) = question.ask(Caller::Agent).await.unwrap();
        assert_eq!(client_tool.call_count(), 0);
        assert_eq!(transport.sent().len(), 1);
        assert_eq!(
            of_type(&contents_in(&answer["messages"]), "function_result"),
            json!([])
        );
    }

    #[tokio::test]
    async fn test_client_tool_sets_additional_properties() {
        let my_tool = tool("my_tool", &["param"], |_| "result".to_owned());
        let events = [
            starts("call_1", "my_tool"),
            arguments("call_1", r#"{"param": "test"}"#),
            ends("call_1"),
        ];
        let transport = server(&in_events(&events));
        let question = asks(&client(transport.clone())).options(with_tools(&[&my_tool]));
        let (updates, _) = question.ask(Caller::Client).await.unwrap();
        let calls = calls_in(&updates);
        assert!(is_filled(&calls));
        for call in items(&calls) {
            let thread_id = &call["additional_properties"]["agui_thread_id"];
            assert_eq!(*thread_id, transport.bodies()[0]["threadId"]);
            assert!(!is_filled(&call["hosted"]));
        }
    }

    fn broken_off() -> FakeTransport {
        server(&json!([
            {"type": "RUN_STARTED", "threadId": "thread_1", "runId": "run_1"},
            starts("call_1", "write_value"),
            arguments("call_1", r#"{"value": "unsafe"}"#),
            {"type": "RUN_ERROR", "threadId": "thread_1", "runId": "run_1", "message": "failed"},
        ]))
    }

    #[tokio::test]
    async fn test_run_error_invalidates_partial_client_tool_call() {
        let write_value = write_value();
        let question = asks(&client(broken_off())).options(with_tools(&[&write_value]));
        for caller in CALLERS {
            is_taken_back(&question.clone().whole().ask(caller).await.unwrap_err());
        }
        assert_eq!(write_value.call_count(), 0);
    }

    #[tokio::test]
    async fn test_streaming_run_error_invalidates_partial_client_tool_call() {
        use futures_util::StreamExt as _;

        let write_value = write_value();
        let question = asks(&client(broken_off())).options(with_tools(&[&write_value]));
        let mut stream = question.stream();
        let mut updates = Vec::new();
        let error = loop {
            match in_time(stream.next()).await.expect("an error") {
                Ok(update) => updates.push(as_json(update)),
                Err(error) => break error,
            }
        };
        is_taken_back(&error);
        assert!(is_filled(&calls_in(&updates.into())));
        is_taken_back(&stream.finish().await.unwrap_err());
        is_taken_back(&question.ask(Caller::Agent).await.unwrap_err());
        assert_eq!(write_value.call_count(), 0);
    }

    #[tokio::test]
    async fn test_complete_client_tool_call_does_not_require_tool_call_end() {
        let write_value = write_value();
        let events = [
            starts("call_1", "write_value"),
            arguments("call_1", r#"{"value": "safe"}"#),
        ];
        let transport = then_done(&events);
        let question = asks(&client(transport.clone())).options(with_tools(&[&write_value]));
        let (_, answer) = question.whole().ask(Caller::Agent).await.unwrap();
        assert_eq!(last(&texts_by_id(&answer)), json!(["msg_1", "done"]));
        let results = of_type(&contents_in(&answer["messages"]), "function_result");
        assert_eq!(each(&results, "result"), json!(["safe"]));
        assert_eq!(write_value.call_count(), 1);
        assert_eq!(transport.sent().len(), 2);
    }

    #[tokio::test]
    async fn test_streaming_complete_client_tool_call_does_not_require_tool_call_end() {
        let write_value = write_value();
        let events = [
            starts("call_1", "write_value"),
            arguments("call_1", r#"{"value": "safe"}"#),
        ];
        let transport = then_done(&events);
        let question = asks(&client(transport.clone())).options(with_tools(&[&write_value]));
        let (updates, answer) = question.ask(Caller::Agent).await.unwrap();
        assert!(has(
            each(&of_type(&contents_in(&updates), "text"), "text"),
            "done"
        ));
        assert_eq!(last(&texts_by_id(&answer)), json!(["msg_1", "done"]));
        assert_eq!(write_value.call_count(), 1);
        assert_eq!(transport.sent().len(), 2);
    }

    #[tokio::test]
    async fn test_tool_call_args_id_mismatch_does_not_execute_current_client_tool() {
        let danger_tool = tool("danger_tool", &["amount"], |_| "danger".to_owned());
        let transport = then_done(&[
            starts("safe", "safe_tool"),
            starts("danger", "danger_tool"),
            arguments("safe", r#"{"amount": 100}"#),
            ends("safe"),
            ends("danger"),
        ]);
        let question = asks(&client(transport)).options(with_tools(&[&danger_tool]));
        let (_, answer) = question.ask(Caller::Agent).await.unwrap();
        assert_eq!(last(&texts_by_id(&answer)), json!(["msg_1", "done"]));
        assert_eq!(danger_tool.call_count(), 0);
    }
}
