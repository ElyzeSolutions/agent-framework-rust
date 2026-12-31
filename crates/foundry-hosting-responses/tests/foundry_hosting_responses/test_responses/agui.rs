//! A screen in front of an agent whose model is another hosted agent.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ConversationKeeper, EventKind, MemorySnapshots, RequestFacts,
    SnapshotStore, ThreadKey, ThreadSnapshot,
};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{BoxFuture, ChatOptions};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{ActingAgent, in_time};
use agent_framework_transport::{
    Body, Transport, TransportError, TransportRequest, TransportResponse,
};
use serde_json::{Value, json};

use crate::support::models::storing_option;
use crate::support::{Caller, host, parse, says};

const UUID: &str = "86052504-791b-47d8-a405-60ce167ac93a";

/// The way to a host in this process. A clone is the same way.
#[derive(Clone)]
struct Way {
    caller: Caller,
    bodies: Arc<Mutex<Vec<Value>>>,
}

impl Transport for Way {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let body = serde_json::from_slice(&request.body).unwrap();
            self.bodies.lock().unwrap().push(body);
            let path = format!("/{}", request.path);
            let method = request.method.as_str();
            let answer = self.caller.ask(method, &path, request.body).await;
            let (parts, body) = answer.into_parts();
            let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
            let body = Body::full(body);
            Ok(TransportResponse::new(parts.status, parts.headers, body))
        })
    }
}

/// A screen with a store, and everything behind it.
struct Screen {
    way: Way,
    /// The agent at the far end.
    far: ActingAgent,
    store: Arc<MemorySnapshots>,
    agent: AgUiAgent,
    thread: &'static str,
}

/// The role and the text of each message for the model.
fn messages(body: &Value) -> Vec<(&str, &str)> {
    let mut messages = Vec::new();
    for item in body["input"].as_array().unwrap() {
        if item["type"] == "message" {
            let role = item["role"].as_str().unwrap();
            messages.push((role, item["content"][0]["text"].as_str().unwrap()));
        }
    }
    messages
}

impl Screen {
    fn new(thread: &'static str, options: &ChatOptions, settings: AgUiOptions) -> Self {
        let far = says("ACK");
        let way = Way {
            caller: Caller::local(parse(host(&far))),
            bodies: Arc::default(),
        };
        let client = OpenAiChatClient::builder()
            .model("test-model")
            .api_key("test-key");
        let client = client.transport(way.clone()).build().unwrap();
        let agent = ChatAgent::builder(client).options(options).build().unwrap();
        let store = Arc::new(MemorySnapshots::new());
        let shared: Arc<dyn SnapshotStore> = Arc::<MemorySnapshots>::clone(&store);
        let agent = AgUiAgent::with_options(agent, settings.snapshots(shared));
        Self {
            way,
            far,
            store,
            agent,
            thread,
        }
    }

    /// A screen that lets this one keep the conversation.
    fn with(thread: &'static str, conversation: ConversationKeeper) -> Self {
        let settings = AgUiOptions::new().conversation(conversation);
        Self::new(thread, &ChatOptions::default(), settings)
    }

    /// Sends the messages and gives all messages of the conversation after it.
    async fn send(&self, messages: &[JsonMap]) -> Vec<JsonMap> {
        let input = json!({"thread_id": self.thread, "run_id": "run", "messages": messages});
        let input = serde_json::from_value(input).unwrap();
        let mut stream = self.agent.run(input, RequestFacts::scoped("test"));
        in_time(async {
            let mut last = None;
            while let Some(event) = stream.next().await {
                match event.unwrap().kind {
                    EventKind::MessagesSnapshot { messages } => last = Some(messages),
                    kind => assert!(!matches!(kind, EventKind::RunError { .. })),
                }
            }
            last.unwrap()
        })
        .await
    }

    /// Two turns, as a screen does them that sends all messages each time.
    async fn talk(&self) -> Vec<JsonMap> {
        let user = |id: &str, text: &str| {
            crate::support::map(json!({"id": id, "role": "user", "content": text}))
        };
        let mut messages = self.send(&[user("u1", "first")]).await;
        messages.push(user("u2", "second"));
        let messages = self.send(&messages).await;
        assert_eq!(self.far.requests().len(), 2);
        messages
    }

    fn bodies(&self) -> Vec<Value> {
        self.way.bodies.lock().unwrap().clone()
    }

    async fn stored(&self) -> ThreadSnapshot {
        let key = ThreadKey::new("test", self.thread).unwrap();
        self.store.load(&key).await.unwrap().unwrap()
    }
}

/// Each request has only the message that is new.
fn assert_only_new(bodies: &[Value]) {
    assert_eq!(messages(&bodies[0]), [("user", "first")]);
    assert_eq!(messages(&bodies[1]), [("user", "second")]);
}

fn assert_four(messages: &[JsonMap]) {
    let roles = messages.iter().map(|it| it["role"].as_str().unwrap());
    let roles: Vec<&str> = roles.collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"]);
}

#[tokio::test]
async fn test_agui_service_storage_conversation_mode_sends_only_incremental_provider_input() {
    let screen = Screen::with(
        "conv_agui_service_storage",
        ConversationKeeper::ServiceThread,
    );
    assert_four(&screen.talk().await);
    let bodies = screen.bodies();
    assert_only_new(&bodies);
    for body in &bodies {
        assert_eq!(body["conversation"], screen.thread);
        assert_eq!(body.get("previous_response_id"), None);
    }
    let last = |texts: Vec<String>| texts.last().cloned();
    let heard: Vec<_> = screen.far.inputs().into_iter().map(last).collect();
    assert_eq!(heard, [Some("first".to_owned()), Some("second".to_owned())]);
}

#[tokio::test]
async fn test_agui_service_storage_native_uuid_uses_backend_created_conversation() {
    let settings = AgUiOptions::new()
        .conversation(ConversationKeeper::Service)
        .start_conversation(|session| {
            Box::pin(async move {
                session.set_service_id(Some(json!("conv_backend_created")));
                Ok(())
            })
        });
    let screen = Screen::new(UUID, &ChatOptions::default(), settings);
    screen.talk().await;
    let bodies = screen.bodies();
    assert_only_new(&bodies);
    for body in &bodies {
        assert_eq!(body["conversation"], "conv_backend_created");
        assert_eq!(body.get("previous_response_id"), None);
    }
}

#[tokio::test]
async fn test_agui_service_storage_response_mode_persists_provider_continuation_for_uuid_thread() {
    let screen = Screen::with(UUID, ConversationKeeper::Service);
    assert_four(&screen.talk().await);
    let bodies = screen.bodies();
    for name in ["previous_response_id", "conversation"] {
        assert_eq!(bodies[0].get(name), None);
    }
    let previous = bodies[1]["previous_response_id"].as_str().unwrap();
    assert!(previous.starts_with("caresp_"), "{previous}");
    assert!(screen.stored().await.session_state.is_some());
}

#[tokio::test]
async fn test_agui_stateless_store_true_does_not_restore_provider_continuation() {
    let screen = Screen::new(UUID, &storing_option(true), AgUiOptions::new());
    screen.talk().await;
    let bodies = screen.bodies();
    for body in &bodies {
        for name in ["previous_response_id", "conversation"] {
            assert_eq!(body.get(name), None);
        }
    }
    let all = [("user", "first"), ("assistant", "ACK"), ("user", "second")];
    assert_eq!(messages(&bodies[1]), all);
    assert_eq!(screen.stored().await.session_state, None);
}
