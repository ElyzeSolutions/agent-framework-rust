//! An agent with security labels.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Result};
use agent_framework_core::{
    AgentExt, ChatRequest, ContextProvider, Delivery, IntoMessages, MiddlewareSet, Session, Tool,
    ToolCall,
};
use agent_framework_security::{Label, LabelTracker, PolicyEnforcer, SecureAgent};
use agent_framework_testkit::{FakeClient, answer, contents, in_time, say};
use serde_json::{Value, json};

use super::{Seen, map, source};

/// An agent, its security and one session.
pub struct Talk {
    pub client: FakeClient,
    pub secure: Arc<SecureAgent>,
    pub session: Session,
    pub builder: ChatAgentBuilder,
    pub is_streamed: bool,
}

impl Talk {
    pub fn new(client: FakeClient) -> Self {
        Self::with(client, SecureAgent::default())
    }

    /// Asks a person in the place of a block.
    pub fn asking(client: FakeClient) -> Self {
        let policy = PolicyEnforcer::new().ask_person();
        Self::with(client, SecureAgent::new(LabelTracker::new(), policy))
    }

    pub fn with(client: FakeClient, secure: SecureAgent) -> Self {
        let secure = Arc::new(secure);
        let builder = ChatAgent::builder(client.clone());
        Self {
            builder: builder.shared_provider(Arc::clone(&secure) as _),
            client,
            secure,
            session: Session::new(),
            is_streamed: false,
        }
    }

    pub fn build(mut self, change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder) -> Self {
        self.builder = change(self.builder);
        self
    }

    pub fn tool(self, tool: &Tool) -> Self {
        let tool = tool.clone();
        self.build(|agent| agent.tools(tool))
    }

    /// The provider stands in front of this one.
    pub fn then(self, provider: impl ContextProvider + 'static) -> Self {
        self.build(|agent| agent.provider(provider))
    }

    pub fn session(mut self, session: &Session) -> Self {
        self.session = session.clone();
        self
    }

    pub fn streamed(mut self, is_streamed: bool) -> Self {
        self.is_streamed = is_streamed;
        self
    }

    pub async fn try_say(&self, input: impl IntoMessages) -> Result<AgentResponse> {
        let agent = self.builder.clone().build().unwrap();
        let mut request = agent_framework_core::RunRequest::new(input);
        request.session = Some(self.session.clone());
        if self.is_streamed {
            request.delivery = Delivery::Streamed;
        }
        in_time(agent_framework_core::Agent::respond(&agent, request).finish()).await
    }

    pub async fn say(&self, input: impl IntoMessages) -> AgentResponse {
        self.try_say(input).await.unwrap()
    }

    /// The label of the conversation.
    pub fn label(&self) -> Label {
        label_in(&self.secure, &self.session)
    }

    /// The names of all rules that a call broke, in order.
    pub fn audit(&self) -> Vec<String> {
        let log = self.secure.scope(&self.session).audit_log().unwrap();
        let kind = |entry: &JsonMap| {
            let kind = entry.get("subtype").or_else(|| entry.get("type"));
            kind.unwrap().as_str().unwrap().to_owned()
        };
        log.iter().map(kind).collect()
    }
}

pub fn label_in(secure: &SecureAgent, session: &Session) -> Label {
    secure.scope(session).context_label().unwrap()
}

/// Gives messages to a run that calls no tool. The answer is the label of the conversation.
pub async fn replay(secure: &Arc<SecureAgent>, session: &Session, input: Vec<Message>) -> Label {
    let agent = ChatAgent::builder(FakeClient::new([say("ok")]));
    let agent = agent.shared_provider(Arc::clone(secure) as _);
    let agent = agent.build().unwrap();
    in_time(agent.run(input).session(session)).await.unwrap();
    label_in(secure, session)
}

/// The same with a new session and the usual settings.
pub async fn first_replay(input: Vec<Message>) -> Label {
    let secure = Arc::new(SecureAgent::default());
    replay(&secure, &Session::new(), input).await
}

/// A model that calls a tool without arguments and says `done` then.
pub fn calls(name: &str) -> FakeClient {
    calls_with(name, json!({}))
}

pub fn calls_with(name: &str, arguments: Value) -> FakeClient {
    let call = Content::function_call("call-1", name, map(arguments));
    FakeClient::new([answer(vec![call]), say("done")])
}

/// A tool of the program that takes only trusted calls. It counts its calls.
pub fn protected(limit: &str) -> (Tool, Seen) {
    let policy = json!({"source_integrity": "trusted", "max_allowed_confidentiality": limit});
    source("protected_action", policy, vec![Content::text("done")])
}

/// The middleware of a provider for a direct call.
pub fn chain(secure: &SecureAgent) -> Vec<Arc<dyn agent_framework_core::Middleware<ToolCall>>> {
    let MiddlewareSet { tool, .. } = secure.middleware();
    tool
}

/// A tool of the framework for hidden contents.
pub fn security_tool(secure: &SecureAgent, name: &str) -> Tool {
    let mut tools = secure.tools().into_iter();
    tools.find(|tool| tool.name() == name).unwrap()
}

/// All that a request sends to the model, as text.
pub fn sent(request: &ChatRequest) -> String {
    let contents = contents(request.messages.visible()).into_iter();
    let contents = contents.map(|content| Value::Object(content.to_json()));
    Value::from_iter(contents).to_string()
}

/// Hides a content as the tracker does it. The answer is what the model sees.
pub async fn hide(secure: &SecureAgent, session: &Session, policy: Value) -> Content {
    let (tool, _) = source(
        "fetch_external",
        policy,
        vec![Content::text("external payload")],
    );
    let mut call = super::guard::within(session, super::call(&tool, json!({})));
    super::run(&chain(secure), &mut call).await.unwrap();
    let hidden = super::output(&call)[0].clone();
    assert!(super::is_reference(&hidden));
    hidden
}

/// A result of a tool as the message of a history.
pub fn result(items: Vec<Content>) -> Message {
    Message::tool(vec![Content::function_result("external-call", items)])
}
