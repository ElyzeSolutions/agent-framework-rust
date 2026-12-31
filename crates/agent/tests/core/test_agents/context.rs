//! Providers around a run: what they add, and what they see at the end.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, ChatResponseUpdate, Content, ContinuationToken, ErrorKind,
    FinishReason, Message, Result, Role, UsageDetails,
};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatContext, ChatOptions, ContextProvider, FinishedTurn, Instructions,
    ResponseFormat, Session, Turn, from_fn,
};
use agent_framework_testkit::{FakeClient, in_time, say, tool, update};
use serde_json::{Value, json};

use crate::support::map;

type Change = Arc<dyn Fn(&mut Turn) + Send + Sync>;

/// Changes the turn before a run, and remembers the turn after it.
#[derive(Clone)]
struct Mock {
    change: Change,
    after: Arc<Mutex<Vec<FinishedTurn>>>,
}

impl Mock {
    fn new(change: impl Fn(&mut Turn) + Send + Sync + 'static) -> Self {
        Self {
            change: Arc::new(change),
            after: Arc::default(),
        }
    }

    /// The only turn that ended.
    fn turn(&self) -> FinishedTurn {
        let after = self.after.lock().unwrap();
        assert_eq!(after.len(), 1);
        after[0].clone()
    }
}

impl ContextProvider for Mock {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        (self.change)(turn);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.after.lock().unwrap().push(turn.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

fn agent(client: &FakeClient, mock: &Mock) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone()).provider(mock.clone());
    builder.build().unwrap()
}

fn system(text: &'static str) -> Mock {
    Mock::new(move |turn| {
        let message = Message::new(Role::SYSTEM, vec![Content::text(text)]);
        turn.add_messages("mock", [message]);
    })
}

/// The messages of the only request, with their roles.
fn sent(client: &FakeClient) -> Vec<(String, String)> {
    let request = &client.requests()[0];
    let entries = request.messages.entries().iter();
    let message = |message: &Message| (message.role.to_string(), message.text());
    entries.map(|entry| message(&entry.message)).collect()
}

fn pair(role: &str, text: &str) -> (String, String) {
    (role.to_owned(), text.to_owned())
}

#[tokio::test]
async fn test_chat_agent_context_providers_model_before_run() {
    let client = FakeClient::default();
    let mock = system("Test context instructions");
    in_time(agent(&client, &mock).run("Hello")).await.unwrap();
    assert_eq!(
        sent(&client)[0],
        pair("system", "Test context instructions")
    );
}

#[tokio::test]
async fn test_chat_agent_context_providers_after_run() {
    let client = FakeClient::new([ChatResponse {
        conversation_id: Some("test-thread-id".to_owned()),
        ..say("test response")
    }]);
    let mock = Mock::new(|_| {});
    let session = Session::new();
    session.set_service_id(Some("test-thread-id".into()));
    in_time(agent(&client, &mock).run("Hello").session(&session))
        .await
        .unwrap();
    let id = mock.turn().session.service_id();
    assert_eq!(id, Some("test-thread-id".into()));
}

fn json_answer() -> ChatOptions {
    let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}});
    ChatOptions {
        response_format: Some(ResponseFormat::schema("answer", schema)),
        ..ChatOptions::default()
    }
}

fn usage(input: u64, output: u64) -> UsageDetails {
    let counts = json!({
        "input_token_count": input,
        "output_token_count": output,
        "total_token_count": input + output,
    });
    serde_json::from_value(counts).unwrap()
}

fn token(text: &str) -> ContinuationToken {
    ContinuationToken(map(json!({"token": text})))
}

/// The provider got the whole answer that the caller got, except for what comes only at the end.
fn check(seen: &AgentResponse, answer: &AgentResponse) {
    assert_eq!(seen.messages, answer.messages);
    assert_eq!(seen.response_id, answer.response_id);
    assert_eq!(seen.usage_details, answer.usage_details);
    assert_eq!(seen.continuation_token, answer.continuation_token);
    assert_eq!(seen.additional_properties, answer.additional_properties);
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let value: Option<Value> = answer.parse().unwrap();
    assert_eq!(value, Some(json!({"answer": "ok"})));
}

#[tokio::test]
async fn test_context_provider_receives_full_agent_response_non_streaming() {
    let client = FakeClient::new([ChatResponse {
        response_id: Some("resp_full".to_owned()),
        created_at: Some("2026-07-07T12:00:00Z".to_owned()),
        finish_reason: Some(FinishReason::STOP),
        usage_details: Some(usage(3, 2)),
        continuation_token: Some(token("next")),
        additional_properties: map(json!({"provider": "test"})),
        ..say(r#"{"answer": "ok"}"#)
    }]);
    let mock = Mock::new(|_| {});
    let agent = agent(&client, &mock);
    let answer = agent.run("Hello").options(json_answer());
    let answer = in_time(answer.into_future()).await.unwrap();
    check(&mock.turn().answer, &answer);
    assert_eq!(answer.response_id.as_deref(), Some("resp_full"));
    assert_eq!(answer.created_at.as_deref(), Some("2026-07-07T12:00:00Z"));
    assert_eq!(answer.usage_details, Some(usage(3, 2)));
    assert_eq!(answer.continuation_token, Some(token("next")));
    assert_eq!(answer.additional_properties["provider"], "test");
}

#[tokio::test]
async fn test_context_provider_receives_full_agent_response_streaming() {
    let contents = vec![
        Content::text(r#"{"answer": "ok"}"#),
        Content::usage(usage(4, 3)),
    ];
    let client = FakeClient::new([vec![ChatResponseUpdate {
        response_id: Some("resp_stream_full".to_owned()),
        created_at: Some("2026-07-07T12:01:00Z".to_owned()),
        finish_reason: Some(FinishReason::STOP),
        continuation_token: Some(token("stream-next")),
        additional_properties: Some(map(json!({"provider": "stream-test"}))),
        ..update(contents)
    }]]);
    let mock = Mock::new(|_| {});
    let agent = agent(&client, &mock);
    let answer = agent.run("Hello").options(json_answer());
    let answer = in_time(answer.stream().finish()).await.unwrap();
    check(&mock.turn().answer, &answer);
    assert_eq!(answer.response_id.as_deref(), Some("resp_stream_full"));
    assert_eq!(answer.created_at.as_deref(), Some("2026-07-07T12:01:00Z"));
    assert_eq!(answer.usage_details, Some(usage(4, 3)));
    assert_eq!(answer.continuation_token, Some(token("stream-next")));
    assert_eq!(answer.additional_properties["provider"], "stream-test");
}

#[tokio::test]
async fn test_context_provider_after_run_preserves_lazy_structured_value_parsing() {
    let client = FakeClient::new([say("not-json")]);
    let mock = Mock::new(|_| {});
    let agent = agent(&client, &mock);
    let answer = agent.run("Hello").options(json_answer());
    let answer = in_time(answer.into_future()).await.unwrap();
    assert_eq!(mock.turn().answer.text(), "not-json");
    let error = answer.parse::<Value>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("not valid JSON"));
}

#[tokio::test]
async fn test_chat_agent_context_providers_messages_adding() {
    let mock = Mock::new(|_| {});
    in_time(agent(&FakeClient::default(), &mock).run("Hello"))
        .await
        .unwrap();
    let turn = mock.turn();
    assert_eq!(turn.input, [Message::user("Hello")]);
    assert_eq!(turn.answer.text(), "test response - Hello");
}

#[tokio::test]
async fn test_chat_agent_context_instructions_in_messages() {
    let client = FakeClient::default();
    let mock = system("Context-specific instructions");
    let agent = agent(&client, &mock)
        .to_builder()
        .instructions("Agent instructions");
    in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    let expected = [
        pair("system", "Context-specific instructions"),
        pair("user", "Hello"),
    ];
    assert_eq!(sent(&client), expected);
    // The client puts the instructions of the agent where its service wants them.
    let instructions = client.requests()[0].options.instructions.clone();
    assert_eq!(instructions, Some("Agent instructions".into()));
}

#[tokio::test]
async fn test_chat_agent_no_context_instructions() {
    let client = FakeClient::default();
    let agent = agent(&client, &Mock::new(|_| {})).to_builder();
    let agent = agent.instructions("Agent instructions").build().unwrap();
    in_time(agent.run("Hello")).await.unwrap();
    assert_eq!(sent(&client), [pair("user", "Hello")]);
}

#[tokio::test]
async fn test_chat_agent_run_stream_context_providers() {
    let client = FakeClient::default();
    let mock = system("Stream context instructions");
    in_time(agent(&client, &mock).run("Hello").stream().finish())
        .await
        .unwrap();
    assert_eq!(sent(&client)[0].1, "Stream context instructions");
    assert_eq!(mock.turn().input.len(), 1);
}

#[tokio::test]
async fn test_chat_agent_context_providers_with_service_session_id() {
    let client = FakeClient::new([ChatResponse {
        conversation_id: Some("service-thread-123".to_owned()),
        ..say("test response")
    }]);
    let mock = Mock::new(|_| {});
    let session = Session::new();
    session.set_service_id(Some("existing-thread-id".into()));
    in_time(agent(&client, &mock).run("Hello").session(&session))
        .await
        .unwrap();
    let id = mock.turn().session.service_id();
    assert_eq!(id, Some("service-thread-123".into()));
}

#[test]
fn test_agent_create_session_with_context_providers() {
    let agent = agent(&FakeClient::default(), &Mock::new(|_| {}));
    let ids: Vec<_> = agent
        .providers()
        .iter()
        .map(|one| one.id().to_owned())
        .collect();
    assert_eq!(ids, ["mock"]);
}

#[tokio::test]
async fn test_chat_agent_context_provider_adds_tools_when_agent_has_none() {
    let client = FakeClient::default();
    let mock =
        Mock::new(|turn| turn.add_tool(tool("context_tool", &["text"], |_| "ok".to_owned())));
    let agent = agent(&client, &mock);
    assert!(agent.options().tools.is_empty());
    in_time(agent.run("Hello")).await.unwrap();
    let tools = client.requests()[0].options.tools.clone();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name(), "context_tool");
    assert!(agent.options().tools.is_empty());
}

#[tokio::test]
async fn test_chat_agent_context_provider_adds_instructions_when_agent_has_none() {
    let client = FakeClient::default();
    let mock = Mock::new(|turn| turn.add_instructions("Context-provided instructions"));
    let agent = agent(&client, &mock);
    assert_eq!(agent.options().instructions, None);
    in_time(agent.run("Hello")).await.unwrap();
    let instructions = client.requests()[0].options.instructions.clone();
    assert_eq!(instructions, Some("Context-provided instructions".into()));
}

#[tokio::test]
async fn test_chat_agent_context_provider_appends_to_structured_instructions() {
    let blocks = [
        json!({"type": "text", "text": "Stable.", "block_options": {"pinned": true}}),
        json!({"type": "text", "text": "Dynamic."}),
    ];
    let client = FakeClient::default();
    let mock = Mock::new(|turn| turn.add_instructions("Context-provided instructions"));
    let agent = agent(&client, &mock).to_builder();
    let agent = agent.instructions(Instructions::Parts(blocks.to_vec()));
    in_time(agent.build().unwrap().run("Hello")).await.unwrap();
    let mut expected = blocks.to_vec();
    expected.push("Context-provided instructions".into());
    let instructions = client.requests()[0].options.instructions.clone();
    assert_eq!(instructions, Some(Instructions::Parts(expected)));
}

#[tokio::test]
async fn test_chat_agent_context_provider_adds_middleware_when_agent_has_none() {
    let calls = Arc::new(Mutex::new(0));
    let count = Arc::clone(&calls);
    let mock = Mock::new(move |turn| {
        let count = Arc::clone(&count);
        turn.add_chat_middleware(from_fn(move |context: &mut ChatContext, next| {
            *count.lock().unwrap() += 1;
            Box::pin(async move { next.run(context).await })
        }));
    });
    in_time(agent(&FakeClient::default(), &mock).run("Hello"))
        .await
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), 1);
}
