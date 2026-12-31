//! Clients of a project without a service.

use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{ChatResponse, Content, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery, Environment, Tool};
use agent_framework_foundry::project::FoundryProjectBuilder;
use agent_framework_foundry::{FoundryChatClient, FoundryProject};
use agent_framework_openai::client::{CredentialError, TokenCredential};
use agent_framework_transport::BoxFuture;
use agent_framework_transport::usage::FeatureMask;
use futures_util::StreamExt as _;
use serde_json::Value;

use crate::answers::Read;
use crate::requests::{Service, map, run, with_tools};

/// The address of a project that nobody has.
pub const ENDPOINT: &str = "https://test.services.ai.azure.com/api/projects/demo";

/// A project with the transport of the program. The framework adds nothing.
pub fn given(service: &Service) -> FoundryProject {
    FoundryProject::from_transport(service.clone())
}

/// A client with the project of the program.
pub fn client_of(service: &Service) -> FoundryChatClient {
    let builder = FoundryChatClient::builder().model("test-model");
    builder.project(given(service)).build().unwrap()
}

/// A client that must not send anything.
pub fn client() -> FoundryChatClient {
    client_of(&Service::new())
}

/// Gives the token `secret-1`, then `secret-2`, and remembers the scope.
#[derive(Default)]
pub struct Tokens {
    pub count: AtomicUsize,
}

impl TokenCredential for Tokens {
    fn token<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        assert_eq!(scope, "https://ai.azure.com/.default");
        let count = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        Box::pin(async move { Ok(format!("secret-{count}")) })
    }
}

/// A count of features that no other test uses.
pub fn own_mask() -> &'static FeatureMask {
    Box::leak(Box::new(FeatureMask::new()))
}

/// A project that signs in itself and sends to this service.
pub fn own(service: &Service) -> FoundryProjectBuilder {
    let service = service.clone();
    FoundryProject::builder()
        .environment(Environment::empty())
        .endpoint(ENDPOINT)
        .credential(Tokens::default())
        .usage(own_mask())
        .connect_with(move |_| Ok(service.clone()))
}

/// Sends a request and reads the whole answer.
pub fn send(client: &impl ChatClient, request: ChatRequest) -> Result<ChatResponse> {
    let request = request.with_delivery(Delivery::Whole);
    run(async { client.respond(request).finish().await })
}

/// Sends a request and reads all updates.
pub fn read(client: &impl ChatClient, request: ChatRequest) -> Read {
    run(async {
        let mut stream = client.respond(request);
        let mut updates = Vec::new();
        while let Some(Ok(update)) = stream.next().await {
            updates.push(update);
        }
        let end = stream.finish().await;
        Read { updates, end }
    })
}

/// The body that this client writes, without sending it.
pub fn body_of(request: &ChatRequest) -> Result<Value> {
    client().prepare(request)?.to_json()
}

/// The input that this client writes for a conversation that the service does not keep.
pub fn input_of(messages: Vec<Message>) -> Result<Vec<Value>> {
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    Ok(client()
        .prepare(&ChatRequest::new(messages, options))?
        .input)
}

/// A tool as the service gets it.
pub fn sent_tool(tool: Tool) -> Result<Value> {
    let request = ChatRequest::new(vec![Message::user("Hello")], with_tools(vec![tool]));
    let tools = body_of(&request)?["tools"].take();
    let [tool] = <[_; 1]>::try_from(crate::requests::list(&tools)).unwrap();
    Ok(tool)
}

/// A tool of the service with this JSON.
pub fn raw_tool(json: Value) -> Tool {
    Tool::service(map(json))
}

/// The requests for a consent.
pub fn consents(contents: &[Content]) -> Vec<Value> {
    let consents = contents
        .iter()
        .filter(|it| it.type_name() == "oauth_consent_request");
    consents.map(|it| Value::Object(it.to_json())).collect()
}
