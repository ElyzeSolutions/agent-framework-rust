//! One conversation from the view of its entity. In Python each agent here is a mock without a memory, so it gets the whole
//! conversation each time.

mod test_agent_entity_init {
    use crate::host::{Host, Plain};

    #[test]
    fn test_init_creates_entity() {
        let host = Host::new(Plain::say("x").durable());
        let state = host.state();
        assert_eq!(state.message_count(), 0);
        assert_eq!(host.raw()["data"].get("extensionData"), None);
        assert_eq!(host.raw()["schemaVersion"], "2.0.0");
    }

    #[test]
    fn test_init_stores_agent_reference() {
        assert_eq!(
            Plain::say("x").named("TestAgent").durable().name(),
            "TestAgent"
        );
    }
}

mod test_durable_task_entity_state_provider {
    use serde_json::json;

    use crate::host::{Host, Plain};

    #[tokio::test]
    async fn test_reset_persists_cleared_state() {
        let mut state = crate::state::empty("2.0.0");
        state["data"]["conversationHistory"] = json!([{
            "$type": "request",
            "correlationId": "corr-existing-1",
            "createdAt": "2024-01-01T00:00:00+00:00",
            "messages": [{"role": "user", "contents": [{"$type": "text", "text": "msg1"}]}],
        }]);
        let mut host = Host::new(Plain::say("x").durable()).with_state(&state);
        host.reset().await;
        assert_eq!(host.writes, 1);
        assert_eq!(host.raw(), crate::state::empty("2.0.0"));
    }
}

mod test_agent_entity_run_agent {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::BoxFuture;
    use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Result};
    use agent_framework_durable::{TurnInfo, TurnListener};
    use serde_json::json;

    use crate::history::texts;
    use crate::host::{Host, Plain};

    #[derive(Clone, Default)]
    struct Heard {
        parts: Arc<Mutex<Vec<(String, TurnInfo)>>>,
        answers: Arc<Mutex<Vec<(String, TurnInfo)>>>,
    }

    impl TurnListener for Heard {
        fn update<'a>(
            &'a self,
            update: &'a AgentResponseUpdate,
            turn: &'a TurnInfo,
        ) -> BoxFuture<'a, Result<()>> {
            let part = (update.text(), turn.clone());
            self.parts.lock().unwrap().push(part);
            Box::pin(std::future::ready(Ok(())))
        }

        fn answer<'a>(
            &'a self,
            answer: &'a AgentResponse,
            turn: &'a TurnInfo,
        ) -> BoxFuture<'a, Result<()>> {
            let answer = (answer.text(), turn.clone());
            self.answers.lock().unwrap().push(answer);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    fn check(turn: &TurnInfo, expected: [&str; 4]) {
        let known = [
            &turn.agent_name,
            &turn.correlation_id,
            &turn.session_id,
            &turn.request_message,
        ];
        assert_eq!(known, expected);
    }

    #[tokio::test]
    async fn test_run_executes_agent() {
        let mut host = Host::new(Plain::say("Test response").durable());
        let answer = host.say("Test message", "corr-entity-1").await;
        assert_eq!(answer.text(), "Test response");
        assert_eq!(host.result_text("corr-entity-1"), "Test response");
        let receipt = &host.raw()["data"]["completionReceipts"]["corr-entity-1"];
        assert_eq!(receipt["resultState"], "available");
    }

    #[tokio::test]
    async fn test_run_agent_streaming_callbacks_invoked() {
        let updates = ["Hello", " world"].map(|text| AgentResponseUpdate {
            contents: vec![Content::text(text)],
            ..AgentResponseUpdate::default()
        });
        let agent = Plain::say("Hello world").named("StreamingAgent");
        let agent = agent.streaming(updates.to_vec());
        let heard = Heard::default();
        let durable = agent.durable().with_listener(Arc::new(heard.clone()));
        let mut host = Host::of(durable, "session-1");
        let answer = host.say("Tell me something", "corr-stream-1").await;
        assert!(answer.text().contains("Hello"));

        let expected = [
            "StreamingAgent",
            "corr-stream-1",
            "session-1",
            "Tell me something",
        ];
        let parts = heard.parts.lock().unwrap();
        let texts: Vec<_> = parts.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["Hello", " world"]);
        for (_, turn) in parts.iter() {
            check(turn, expected);
        }
        let answers = heard.answers.lock().unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].0, "Hello world");
        check(&answers[0].1, expected);
    }

    #[tokio::test]
    async fn test_run_agent_final_callback_without_streaming() {
        let heard = Heard::default();
        let agent = Plain::say("Final response").named("NonStreamingAgent");
        let durable = agent.durable().with_listener(Arc::new(heard.clone()));
        let mut host = Host::of(durable, "session-2");
        assert_eq!(
            host.say("Hi", "corr-final-1").await.text(),
            "Final response"
        );
        assert_eq!(heard.parts.lock().unwrap().len(), 0);
        let answers = heard.answers.lock().unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].0, "Final response");
        check(
            &answers[0].1,
            ["NonStreamingAgent", "corr-final-1", "session-2", "Hi"],
        );
    }

    #[tokio::test]
    async fn test_run_agent_updates_conversation_history() {
        let mut host = Host::new(Plain::say("Agent response").durable());
        host.say("User message", "corr-entity-2").await;
        let expected = [("user", "User message"), ("assistant", "Agent response")];
        let expected = expected.map(|(role, text)| (role.to_owned(), text.to_owned()));
        assert_eq!(host.talk(), expected);
        assert_eq!(host.result_text("corr-entity-2"), "Agent response");
        let receipt = &host.raw()["data"]["completionReceipts"]["corr-entity-2"];
        assert_eq!(receipt["resultState"], "available");
    }

    #[tokio::test]
    async fn test_run_agent_increments_message_count() {
        let mut host = Host::new(Plain::say("Response").durable());
        for (count, turn) in ["a", "b", "c"].into_iter().enumerate() {
            assert_eq!(host.state().message_count(), 2 * count);
            host.say(&format!("Message {turn}"), turn).await;
        }
        assert_eq!(host.state().message_count(), 6);
    }

    #[tokio::test]
    async fn test_run_agent_multiple_conversations() {
        let mut host = Host::new(Plain::say("Response").durable());
        for turn in ["a", "b", "c"] {
            host.say(&format!("Message {turn}"), turn).await;
        }
        assert_eq!(host.state().message_count(), 6);
        for part in ["terminalResults", "completionReceipts"] {
            let known = host.raw()["data"][part].as_object().unwrap().clone();
            let mut known: Vec<_> = known.into_iter().map(|(turn, _)| turn).collect();
            known.sort();
            assert_eq!(known, ["a", "b", "c"], "{part}");
        }
    }

    #[tokio::test]
    async fn test_run_filters_reasoning_content_from_replayed_history() {
        let mut state = crate::state::empty("2.0.0");
        let at = "2026-01-01T00:00:00+00:00";
        state["data"]["conversationHistory"] = json!([
            {"$type": "request", "correlationId": "q", "createdAt": at, "messages": [
                {"role": "user", "contents": [{"$type": "text", "text": "Hi"}]}]},
            {"$type": "response", "correlationId": "r", "createdAt": at, "messages": [
                {"role": "assistant", "contents": [
                    {"$type": "reasoning", "text": "Let me think."},
                    {"$type": "text", "text": "Hello there."},
                ]}]},
        ]);
        let agent = Plain::say("Response");
        let mut host = Host::new(agent.durable()).with_state(&state);
        host.say("What next?", "corr-entity-replay").await;
        let input = agent.last_input();
        assert_eq!(texts(&input), ["Hi", "Hello there.", "What next?"]);
        let kinds = input.iter().flat_map(|message| &message.contents);
        assert!(kinds.map(Content::type_name).all(|kind| kind == "text"));
        let saved = &host.raw()["data"]["conversationHistory"][1]["messages"][0]["contents"];
        assert_eq!(saved[0]["$type"], "reasoning");
        assert_eq!(saved[1]["$type"], "text");
        assert_eq!(host.result_text("corr-entity-replay"), "Response");
    }
}

mod test_agent_entity_reset {
    use serde_json::json;

    use crate::host::{Host, Plain};

    #[tokio::test]
    async fn test_reset_clears_conversation_history() {
        let mut state = crate::state::empty("2.0.0");
        state["data"]["conversationHistory"] = json!([
            {"$type": "request", "correlationId": "test-1", "createdAt": "2026-01-01T00:00:00Z", "messages": [
                {"role": "user", "contents": [{"$type": "text", "text": "msg1"}]}]},
        ]);
        let mut host = Host::new(Plain::say("x").durable()).with_state(&state);
        host.reset().await;
        assert_eq!(host.raw(), crate::state::empty("2.0.0"));
    }

    #[tokio::test]
    async fn test_reset_with_extension_data() {
        let turn = json!({
            "correlationId": "corr-reset",
            "outcome": "succeeded",
            "completedAt": "2024-01-01T00:00:00+00:00",
            "resultExpiresAt": "2024-01-01T00:05:00+00:00",
        });
        let mut state = crate::state::empty("2.0.0");
        let data = &mut state["data"];
        data["extensionData"] = json!({"some_key": "some_value"});
        let mut result = turn.clone();
        result["response"] = json!({"messages": [
            {"role": "assistant", "contents": [{"$type": "text", "text": "value"}]}]});
        data["terminalResults"]["corr-reset"] = result;
        let mut receipt = turn.clone();
        receipt["resultState"] = "available".into();
        data["completionReceipts"]["corr-reset"] = receipt;

        let mut host = Host::new(Plain::say("x").durable()).with_state(&state);
        host.reset().await;
        let raw = host.raw();
        assert_eq!(host.state().message_count(), 0);
        assert_eq!(
            raw["data"]["extensionData"],
            json!({"some_key": "some_value"})
        );
        assert_eq!(raw["data"]["terminalResults"], json!({}));
        let receipt = &raw["data"]["completionReceipts"]["corr-reset"];
        assert_eq!(receipt["resultState"], "unavailable");
        for (name, value) in turn.as_object().unwrap() {
            assert_eq!(&receipt[name], value, "{name}");
        }
        crate::state::at(receipt["resultUnavailableAt"].as_str().unwrap());
    }

    #[tokio::test]
    async fn test_reset_clears_message_count() {
        let mut host = Host::new(Plain::say("x").durable());
        host.reset().await;
        assert_eq!(host.state().message_count(), 0);
    }

    #[tokio::test]
    async fn test_reset_after_conversation() {
        let mut host = Host::new(Plain::say("Response").durable());
        host.say("Message 1", "corr-entity-10a").await;
        host.say("Message 2", "corr-entity-10b").await;
        assert_eq!(host.state().message_count(), 4);
        host.reset().await;
        assert_eq!(host.state().message_count(), 0);
    }
}

mod test_error_handling {
    use agent_framework_core::types::{Content, ContentKind, Error, ErrorContent, ErrorKind};
    use serde_json::Value;

    use crate::host::{Host, Plain};

    async fn fail(kind: ErrorKind, text: &str) -> (Host, ErrorContent) {
        let agent = Plain::new([Err(Error::new(kind, text))]);
        let mut host = Host::new(agent.durable());
        let answer = host.say("Test message", "failed").await;
        assert_eq!(answer.messages.len(), 1);
        let Some(Content {
            kind: ContentKind::Error(error),
            ..
        }) = answer.messages[0].contents.first()
        else {
            panic!("the first part says what is wrong");
        };
        (host, error.clone())
    }

    #[tokio::test]
    async fn test_run_agent_handles_agent_exception() {
        let (_, error) = fail(ErrorKind::Agent, "Agent failed").await;
        assert_eq!(error.message.as_deref(), Some("Agent failed"));
        assert_eq!(error.error_code.as_deref(), Some("Agent"));
    }

    #[tokio::test]
    async fn test_run_agent_handles_value_error() {
        let (_, error) = fail(ErrorKind::InvalidValue, "Invalid input").await;
        assert_eq!(error.message.as_deref(), Some("Invalid input"));
        assert_eq!(error.error_code.as_deref(), Some("InvalidValue"));
    }

    #[tokio::test]
    async fn test_run_agent_handles_timeout_error() {
        let (_, error) = fail(ErrorKind::ChatClient, "Request timeout").await;
        assert_eq!(error.error_code.as_deref(), Some("ChatClient"));
    }

    #[tokio::test]
    async fn test_run_agent_preserves_message_on_error() {
        let (host, _) = fail(ErrorKind::Agent, "Error").await;
        assert_eq!(
            host.talk(),
            [("user".to_owned(), "Test message".to_owned())]
        );
        let raw = host.raw();
        let result = &raw["data"]["terminalResults"]["failed"];
        let content: &Value = &result["response"]["messages"][0]["contents"][0];
        assert_eq!(content["message"], "Error");
        assert_eq!(
            raw["data"]["completionReceipts"]["failed"]["outcome"],
            "failed"
        );
    }
}

mod test_conversation_history {
    use crate::history::answer;
    use crate::host::{Host, Plain};

    #[tokio::test]
    async fn test_conversation_history_has_timestamps() {
        let mut host = Host::new(Plain::say("Response").durable());
        host.say("Message", "corr-entity-history-1").await;
        let raw = host.raw();
        let entries = raw["data"]["conversationHistory"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            crate::state::at(entry["createdAt"].as_str().unwrap());
        }
    }

    #[tokio::test]
    async fn test_conversation_history_ordering() {
        let answers = ["Response 1", "Response 2", "Response 3"].map(|text| Ok(answer(text)));
        let mut host = Host::new(Plain::new(answers).durable());
        for number in 1..=3 {
            host.say(&format!("Message {number}"), &format!("turn-{number}"))
                .await;
        }
        let texts: Vec<_> = host.talk().into_iter().map(|(_, text)| text).collect();
        let expected = [
            "Message 1",
            "Response 1",
            "Message 2",
            "Response 2",
            "Message 3",
            "Response 3",
        ];
        assert_eq!(texts, expected);
    }

    #[tokio::test]
    async fn test_conversation_history_role_alternation() {
        let mut host = Host::new(Plain::say("Response").durable());
        host.say("Message 1", "a").await;
        host.say("Message 2", "b").await;
        let roles: Vec<_> = host.talk().into_iter().map(|(role, _)| role).collect();
        assert_eq!(roles, ["user", "assistant", "user", "assistant"]);
    }
}

mod test_run_request_support {
    use std::sync::Arc;

    use agent_framework_core::types::Role;
    use agent_framework_core::{JsonSchemaFormat, ResponseFormat, ToolChoice};
    use agent_framework_durable::DurableRunRequest;
    use serde_json::{Value, json};

    use crate::host::{Host, Plain};

    fn request(text: &str, turn: &str) -> DurableRunRequest {
        DurableRunRequest::new(text, turn).unwrap()
    }

    #[tokio::test]
    async fn test_run_agent_with_run_request_object() {
        let mut host = Host::new(Plain::say("Response").durable());
        let request = request("Test message", "corr-runreq-1");
        assert_eq!(
            host.run(request.to_json().unwrap()).await.text(),
            "Response"
        );
    }

    #[tokio::test]
    async fn test_run_agent_with_dict_request() {
        let mut host = Host::new(Plain::say("Response").durable());
        let request = json!({
            "message": "Test message",
            "role": "system",
            "enable_tool_calls": false,
            "correlationId": "corr-runreq-2",
        });
        assert_eq!(host.run(request).await.text(), "Response");
    }

    #[tokio::test]
    async fn test_run_agent_with_string_raises_without_correlation() {
        let agent = Plain::say("Response");
        let mut host = Host::new(agent.durable());
        host.refuse("Simple message".into()).await;
        assert_eq!(agent.requests.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_run_agent_stores_role_in_history() {
        let mut host = Host::new(Plain::say("Response").durable());
        let mut request = request("System message", "corr-runreq-3");
        request.role = Role::SYSTEM;
        host.run(request.to_json().unwrap()).await;
        let first = ("system".to_owned(), "System message".to_owned());
        assert_eq!(host.talk()[0], first);
    }

    #[tokio::test]
    async fn test_run_agent_with_response_format() {
        let mut host = Host::new(Plain::say(r#"{"answer": 42}"#).durable());
        let mut request = request("What is the answer?", "corr-runreq-4");
        request.response_format = Some(ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "answer".to_owned(),
            schema: Arc::new(json!({"type": "object"})),
            strict: true,
            description: None,
        }));
        let answer = host
            .call("run", Some(request.to_json().unwrap()))
            .await
            .unwrap()
            .unwrap();
        let text = &answer["messages"][0]["contents"][0]["text"];
        assert_eq!(*text, Value::from(r#"{"answer": 42}"#));
        // Python leaves the value out for an agent that did not read it. Here the entity always reads it.
        assert_eq!(answer["value"], json!({"answer": 42}));
    }

    #[tokio::test]
    async fn test_run_agent_disable_tool_calls() {
        let agent = Plain::say("Response");
        let mut host = Host::new(agent.durable());
        let mut request = request("Test", "corr-runreq-5");
        request.enable_tool_calls = false;
        assert_eq!(
            host.run(request.to_json().unwrap()).await.text(),
            "Response"
        );
        let requests = agent.requests.lock().unwrap();
        assert_eq!(requests[0].options.tool_choice, Some(ToolChoice::NONE));
    }
}
