//! What the agent gets, and the first events of its answer.

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, PredictState};
use agent_framework_testkit::FakeClient;

use crate::support::*;

/// What the agent gets for these messages with this state and these fields.
async fn received(messages: &Value, state: &Value, fields: &Value) -> Value {
    let stub = Stub::new(&json!([]));
    let options = AgUiOptions::new()
        .state_schema(object(fields))
        .trust_client_instructions(true);
    let input = json!({"messages": messages, "state": state});
    play(&AgUiAgent::with_options(stub.clone(), options), &input).await;
    stub.messages()
}

/// The texts of the messages.
fn texts(messages: &Value) -> Vec<String> {
    let first = |message: &Value| text(&message["contents"][0]["text"]);
    items(messages).map(first).collect()
}

mod test_create_state_context_message {
    use super::*;

    #[tokio::test]
    async fn test_no_state() {
        let messages = received(&user("Hi")["messages"], &json!({}), &json!({})).await;
        assert_eq!(texts(&messages), ["Hi"]);
    }

    #[tokio::test]
    async fn test_no_schema() {
        let state = json!({"key": "value"});
        let messages = received(&user("Hi")["messages"], &state, &json!({})).await;
        assert_eq!(texts(&messages), ["Hi"]);
    }

    #[tokio::test]
    async fn test_creates_message() {
        let state = json!({"document": "Hello world"});
        let fields = json!({"document": {"type": "string"}});
        let messages = received(&user("Hi")["messages"], &state, &fields).await;

        assert_eq!(messages[0]["role"], "user");
        assert_eq!(len(&messages[0]["contents"]), 1);
        let text = &texts(&messages)[0];
        for part in ["Hello world", "Current state", "untrusted data"] {
            assert!(text.contains(part), "{text}");
        }
    }
}

mod test_inject_state_context {
    use super::*;

    fn fields() -> Value {
        json!({"document": {"type": "string"}})
    }

    #[tokio::test]
    async fn test_no_state_message() {
        let messages = received(&user("Hello")["messages"], &json!({}), &json!({})).await;
        assert_eq!(texts(&messages), ["Hello"]);
    }

    #[tokio::test]
    async fn test_empty_messages() {
        let state = json!({"document": "value"});
        assert_eq!(received(&json!([]), &state, &fields()).await, json!([]));
    }

    #[tokio::test]
    async fn test_last_message_not_user() {
        let messages = json!([
            {"role": "user", "content": "Hello"},
            {"role": "assistant", "content": "Hi"},
        ]);
        let received = received(&messages, &json!({"document": "value"}), &fields()).await;
        assert_eq!(texts(&received), ["Hello", "Hi"]);
    }

    #[tokio::test]
    async fn test_injects_before_last_user_message() {
        let messages = json!([
            {"role": "system", "content": "You are helpful"},
            {"role": "user", "content": "Hello"},
        ]);
        let received = received(&messages, &json!({"document": "content"}), &fields()).await;

        assert_eq!(each(&received, "role"), json!(["system", "user", "user"]));
        let texts = texts(&received);
        assert!(texts[0].contains("helpful"));
        assert!(texts[1].contains("Current state"));
        assert!(texts[2].contains("Hello"));
    }
}

/// Is a text message open before the first content of this answer goes out?
async fn opens_early(contents: &Value) -> bool {
    let stub = Stub::new(&json!([{"contents": contents, "role": "assistant"}]));
    let events = types(&play(&AgUiAgent::new(stub), &user("Hi")).await);
    events[1] == "TEXT_MESSAGE_START" && events[2] != "TEXT_MESSAGE_CONTENT"
}

mod test_has_only_tool_calls {
    use super::*;

    fn tool_call() -> Value {
        call("tool1", "call_1", "{}")
    }

    fn part(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    #[tokio::test]
    async fn test_only_tool_calls() {
        assert!(opens_early(&json!([tool_call()])).await);
    }

    #[tokio::test]
    async fn test_tool_call_with_text() {
        assert!(!opens_early(&json!([part("Some text"), tool_call()])).await);
    }

    #[tokio::test]
    async fn test_only_text() {
        assert!(!opens_early(&json!([part("Just text")])).await);
    }

    #[tokio::test]
    async fn test_empty_contents() {
        assert!(!opens_early(&json!([])).await);
    }

    #[tokio::test]
    async fn test_tool_call_with_empty_text() {
        assert!(opens_early(&json!([part(""), tool_call()])).await);
    }
}

mod test_should_suppress_intermediate_snapshot {
    use agent_framework_ag_ui::PredictState;

    use super::*;

    /// Are the messages at the end missing after a run of this tool?
    async fn is_quiet(tool: Option<&str>, rule: Option<&str>, confirms: bool) -> bool {
        let contents = match tool {
            Some(tool) => json!([
                call(tool, "call_1", r#"{"content": "x"}"#),
                function_result("call_1", "done"),
            ]),
            None => json!([{"type": "text", "text": "Hello"}]),
        };
        let mut options = AgUiOptions::new().confirm(confirms);
        if let Some(rule) = rule {
            options = options.predict(PredictState::new("document", rule, "content"));
        }
        let stub = Stub::new(&json!([{"contents": contents}]));
        let events = play(&AgUiAgent::with_options(stub, options), &user("Hi")).await;
        of_type(&events, "MESSAGES_SNAPSHOT") == json!([])
    }

    #[tokio::test]
    async fn test_no_tool_name() {
        assert!(!is_quiet(None, Some("write_doc"), false).await);
    }

    #[tokio::test]
    async fn test_no_config() {
        assert!(!is_quiet(Some("write_doc"), None, false).await);
    }

    #[tokio::test]
    async fn test_confirmation_required() {
        assert!(!is_quiet(Some("write_doc"), Some("write_doc"), true).await);
    }

    #[tokio::test]
    async fn test_tool_not_in_config() {
        assert!(!is_quiet(Some("write_doc"), Some("other_tool"), false).await);
    }

    #[tokio::test]
    async fn test_suppresses_predictive_tool() {
        assert!(is_quiet(Some("write_doc"), Some("write_doc"), false).await);
    }
}

#[tokio::test]
async fn test_run_agent_stream_suppresses_messages_snapshot_if_configured() {
    let stub = Stub::new(&json!([{"contents": [{"type": "text", "text": "Hello"}]}]));
    let options = AgUiOptions::new().send_messages(false);
    let input = in_run("thread-1", "run-1", &user("Hi")["messages"]);
    let events = play(&AgUiAgent::with_options(stub, options), &input).await;

    assert_eq!(of_type(&events, "MESSAGES_SNAPSHOT"), json!([]));
    assert_eq!(len(&of_type(&events, "RUN_FINISHED")), 1);
}

/// Without rules a normal message changes no state.
#[tokio::test]
async fn test_extract_approved_state_updates_no_handler() {
    let client = FakeClient::new([says("Hi")]);
    let events = play(&screen(&client, NO_TOOLS), &user("Hello")).await;
    assert_eq!(of_type(&events, "STATE_SNAPSHOT"), json!([]));
    assert_eq!(of_type(&events, "STATE_DELTA"), json!([]));
}

/// With rules a message without an approval changes no state too.
#[tokio::test]
async fn test_extract_approved_state_updates_no_approval() {
    let client = FakeClient::new([says("Hi")]);
    let options = AgUiOptions::new().predict(PredictState::new("doc", "write", "content"));
    let events = play(&screen_with(&client, NO_TOOLS, options), &user("Hello")).await;
    let states = of_type(&events, "STATE_SNAPSHOT");
    assert!(
        items(&states).all(|event| event["snapshot"].get("doc").is_none()),
        "{states}"
    );
    assert_eq!(of_type(&events, "STATE_DELTA"), json!([]));
}
