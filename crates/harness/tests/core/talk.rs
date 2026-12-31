//! One conversation of an agent with a fake model.
#![allow(dead_code, reason = "each test program uses a part of it")]

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message, Role};
use agent_framework_core::{
    AgentContext, IntoMessages, IntoTools, Middleware, MiddlewareSet, RunRequest, Session, Tool,
};
use agent_framework_testkit::{AgentPlayed, FakeClient, Reply, answer, play_agent, tool};
use serde_json::Value;

/// An agent, its model, and one session.
pub struct Talk {
    pub client: FakeClient,
    pub agent: ChatAgent,
    pub session: Session,
    pub is_streamed: bool,
}

impl Talk {
    /// A conversation with an agent that has these tools and this middleware.
    pub fn new(tools: impl IntoTools, middleware: impl Middleware<AgentContext> + 'static) -> Self {
        Self::build(|agent| {
            agent
                .tools(tools)
                .middleware(MiddlewareSet::new().with_agent(middleware))
        })
    }

    /// The same without middleware.
    pub fn plain(tools: impl IntoTools) -> Self {
        Self::build(|agent| agent.tools(tools))
    }

    /// A conversation with an agent that the test builds.
    pub fn build(change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder) -> Self {
        let client = FakeClient::default();
        let agent = change(ChatAgent::builder(client.clone())).build().unwrap();
        Self {
            client,
            agent,
            session: Session::new(),
            is_streamed: false,
        }
    }

    pub fn streamed(mut self, is_streamed: bool) -> Self {
        self.is_streamed = is_streamed;
        self
    }

    /// Prepares the next answer of the model.
    pub fn then(&self, reply: impl Into<Reply>) -> &Self {
        drop(self.client.clone().then(reply));
        self
    }

    /// The next answer of the model has these calls.
    pub fn calls(&self, calls: impl IntoIterator<Item = Content>) -> &Self {
        self.then(answer(calls.into_iter().collect()))
    }

    /// The next answer of the model is this text.
    pub fn says(&self, text: &str) -> &Self {
        self.then(agent_framework_testkit::say(text))
    }

    /// One turn whose answer does not matter.
    pub async fn goes(&self, input: impl IntoMessages) {
        let _ = self.run(input).await.response();
    }

    /// One turn.
    pub async fn run(&self, input: impl IntoMessages) -> AgentPlayed {
        self.run_with(input, |_| {}).await
    }

    /// One turn with a changed request.
    pub async fn run_with(
        &self,
        input: impl IntoMessages,
        change: impl FnOnce(&mut RunRequest),
    ) -> AgentPlayed {
        let mut request = RunRequest::new(input);
        request.session = Some(self.session.clone());
        change(&mut request);
        play_agent(&self.agent, request, self.is_streamed).await
    }

    /// What the session has under this key.
    pub fn state(&self, key: &str) -> Value {
        self.session.state().unwrap().remove(key).unwrap()
    }

    /// The type names of all parts of the last request to the model.
    pub fn last_request(&self) -> Vec<Message> {
        let requests = self.client.requests();
        let messages = &requests.last().unwrap().messages;
        let messages = messages.entries().iter();
        messages.map(|entry| (*entry.message).clone()).collect()
    }
}

/// The approval requests that the caller got.
pub fn approvals(played: &AgentPlayed) -> Vec<Content> {
    let mut requests = played.requests();
    requests.retain(|content| content.as_approval_request().is_some());
    requests
}

/// The approval requests in the updates of the caller.
pub fn streamed_approvals(played: &AgentPlayed) -> Vec<Content> {
    let contents = played.updates.iter().flat_map(|update| &update.contents);
    let requests = contents.filter(|content| content.as_approval_request().is_some());
    requests.cloned().collect()
}

/// The names of the tools of these requests, or of the calls that the host must answer.
pub fn names(requests: &[Content]) -> Vec<&str> {
    let call = |content: &Content| match content.as_approval_request() {
        Some(request) => request.function_call.as_function_call().is_some(),
        None => true,
    };
    let requests = requests.iter().filter(|content| call(content));
    requests.map(name).collect()
}

fn name(content: &Content) -> &str {
    let call = match content.as_approval_request() {
        Some(request) => request.function_call.as_function_call(),
        None => content.as_function_call(),
    };
    &call.unwrap().name
}

/// A call without arguments.
pub fn empty_call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, JsonMap::new())
}

/// A call with these arguments, as the text of the model.
pub fn call(call_id: &str, name: &str, arguments: impl Into<Value>) -> Content {
    Content::function_call(call_id, name, arguments.into().to_string())
}

/// A tool without arguments that a person must approve. It answers with its text.
pub fn guarded(name: &str, text: &str) -> Tool {
    free(name, text).needs_approval()
}

/// A tool without arguments that runs at once.
pub fn free(name: &str, text: &str) -> Tool {
    let text = text.to_owned();
    tool(name, &[], move |_| text.clone())
}

/// A tool with the argument `value`, which it gives back. A person must approve it.
pub fn guarded_echo(name: &str) -> Tool {
    let run = |arguments: &JsonMap| arguments["value"].as_str().unwrap().to_owned();
    tool(name, &["value"], run).needs_approval()
}

pub fn yes(request: &Content) -> Content {
    request.to_approval_response(true).unwrap()
}

pub fn no(request: &Content) -> Content {
    request.to_approval_response(false).unwrap()
}

pub fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

pub fn assistant(contents: Vec<Content>) -> ChatResponse {
    answer(contents)
}

/// The type names of the parts of each message.
pub fn message_kinds(played: &AgentPlayed) -> Vec<Vec<&str>> {
    let messages = played.response().messages.iter();
    messages
        .map(|message| message.contents.iter().map(Content::type_name).collect())
        .collect()
}

/// How often each kind is in these messages.
pub fn count(messages: &[Message], kind: &str) -> usize {
    let contents = messages.iter().flat_map(|message| &message.contents);
    contents
        .filter(|content| content.type_name() == kind)
        .count()
}
