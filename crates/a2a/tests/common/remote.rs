//! Another agent without a network. It gives prepared answers and remembers what it got.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use a2a_client::{A2AClient, BoxStream, ServiceParams, Transport};
use agent_framework_a2a::protocol::*;
use agent_framework_a2a::transport as a2a_client;
use agent_framework_a2a::{A2AAgent, A2AAgentBuilder, TaskToken};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ContinuationToken, JsonMap, Message as OwnMessage,
};
use agent_framework_core::{Agent, ChatOptions, Delivery, IntoMessages, RunRequest, Session};
use futures_util::{StreamExt as _, stream};
use serde_json::{Value, json};

type Answer<T> = Result<T, A2AError>;

#[derive(Default)]
struct State {
    calls: Vec<&'static str>,
    items: Vec<Answer<StreamResponse>>,
    /// The answers after the next one.
    later: VecDeque<Vec<Answer<StreamResponse>>>,
    messages: Vec<Message>,
    task: Option<Answer<Task>>,
    refuses_streams: bool,
    request: Option<SendMessageRequest>,
    asked: Vec<String>,
}

/// A clone is the same agent.
#[derive(Clone, Default)]
pub struct Remote(Arc<Mutex<State>>);

impl Remote {
    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        change(&mut self.0.lock().unwrap())
    }

    /// Adds an item of the next answer.
    pub fn add(&self, item: impl Into<Item>) {
        self.change(|state| state.items.push(Ok(item.into().0)));
    }

    /// Adds a whole answer. Each call gets one of them.
    pub fn answer(&self, items: Vec<Item>) {
        let items = items.into_iter().map(|item| Ok(item.0)).collect();
        self.change(|state| state.later.push_back(items));
    }

    /// The next answer fails after the items before it.
    pub fn add_error(&self, error: A2AError) {
        self.change(|state| state.items.push(Err(error)));
    }

    /// What `get_task` gives.
    pub fn set_task(&self, task: Answer<Task>) {
        self.change(|state| state.task = Some(task));
    }

    /// Each call for a stream fails.
    pub fn refuse_streams(&self) {
        self.change(|state| state.refuses_streams = true);
    }

    /// The names of all calls.
    pub fn calls(&self) -> Vec<&'static str> {
        self.change(|state| state.calls.clone())
    }

    /// The last request with a message.
    pub fn request(&self) -> SendMessageRequest {
        self.change(|state| state.request.clone()).unwrap()
    }

    /// The ids of the tasks that were followed or read.
    pub fn asked(&self) -> Vec<String> {
        self.change(|state| state.asked.clone())
    }

    /// The last message.
    pub fn message(&self) -> Message {
        self.request().message
    }

    /// All messages, the oldest first.
    pub fn messages(&self) -> Vec<Message> {
        self.change(|state| state.messages.clone())
    }

    /// The settings of an agent that talks to this one.
    pub fn builder(&self) -> A2AAgentBuilder {
        let transport: Box<dyn Transport> = Box::new(self.clone());
        A2AAgent::builder()
            .name("Test Agent")
            .id("test-agent")
            .client(A2AClient::new(transport))
    }

    /// An agent that talks to this one.
    pub async fn agent(&self) -> A2AAgent {
        self.builder().build().await.unwrap()
    }

    fn stream(&self) -> Answer<BoxStream<'static, Answer<StreamResponse>>> {
        if self.change(|state| state.refuses_streams) {
            return Err(A2AError::unsupported_operation("no streams"));
        }
        Ok(stream::iter(self.take_items()).boxed())
    }

    fn take_items(&self) -> Vec<Answer<StreamResponse>> {
        self.change(|state| match state.later.pop_front() {
            Some(items) => items,
            None => std::mem::take(&mut state.items),
        })
    }

    fn remember(&self, request: &SendMessageRequest) {
        self.change(|state| {
            state.messages.push(request.message.clone());
            state.request = Some(request.clone());
        });
    }

    fn call(&self, name: &'static str) {
        self.change(|state| state.calls.push(name));
    }
}

#[async_trait::async_trait]
impl Transport for Remote {
    async fn send_message(
        &self,
        _: &ServiceParams,
        request: &SendMessageRequest,
    ) -> Answer<SendMessageResponse> {
        self.call("send");
        self.remember(request);
        let items = self.take_items();
        let mut items = items.into_iter();
        let first = items.next().expect("no answer is prepared");
        assert!(items.next().is_none(), "a whole answer has one item");
        match first? {
            StreamResponse::Task(task) => Ok(SendMessageResponse::Task(task)),
            StreamResponse::Message(message) => Ok(SendMessageResponse::Message(message)),
            other => panic!("not a whole answer: {other:?}"),
        }
    }

    async fn send_streaming_message(
        &self,
        _: &ServiceParams,
        request: &SendMessageRequest,
    ) -> Answer<BoxStream<'static, Answer<StreamResponse>>> {
        self.call("stream");
        self.remember(request);
        self.stream()
    }

    async fn get_task(&self, _: &ServiceParams, request: &GetTaskRequest) -> Answer<Task> {
        self.call("get");
        self.change(|state| state.asked.push(request.id.clone()));
        self.change(|state| state.task.clone()).unwrap()
    }

    async fn subscribe_to_task(
        &self,
        _: &ServiceParams,
        request: &SubscribeToTaskRequest,
    ) -> Answer<BoxStream<'static, Answer<StreamResponse>>> {
        self.call("subscribe");
        self.change(|state| state.asked.push(request.id.clone()));
        self.stream()
    }

    async fn list_tasks(
        &self,
        _: &ServiceParams,
        _: &ListTasksRequest,
    ) -> Answer<ListTasksResponse> {
        unreachable!()
    }
    async fn cancel_task(&self, _: &ServiceParams, _: &CancelTaskRequest) -> Answer<Task> {
        unreachable!()
    }
    async fn create_push_config(
        &self,
        _: &ServiceParams,
        _: &TaskPushNotificationConfig,
    ) -> Answer<TaskPushNotificationConfig> {
        unreachable!()
    }
    async fn get_push_config(
        &self,
        _: &ServiceParams,
        _: &GetTaskPushNotificationConfigRequest,
    ) -> Answer<TaskPushNotificationConfig> {
        unreachable!()
    }
    async fn list_push_configs(
        &self,
        _: &ServiceParams,
        _: &ListTaskPushNotificationConfigsRequest,
    ) -> Answer<ListTaskPushNotificationConfigsResponse> {
        unreachable!()
    }
    async fn delete_push_config(
        &self,
        _: &ServiceParams,
        _: &DeleteTaskPushNotificationConfigRequest,
    ) -> Answer<()> {
        unreachable!()
    }
    async fn get_extended_agent_card(
        &self,
        _: &ServiceParams,
        _: &GetExtendedAgentCardRequest,
    ) -> Answer<AgentCard> {
        unreachable!()
    }
    async fn destroy(&self) -> Answer<()> {
        Ok(())
    }
}

/// One item of an answer.
pub struct Item(StreamResponse);

macro_rules! item {
    ($($kind:ident($body:ty);)*) => {
        $(impl From<$body> for Item {
            fn from(body: $body) -> Self {
                Self(StreamResponse::$kind(body))
            }
        })*
    };
}

item! {
    Message(Message);
    Task(Task);
    StatusUpdate(TaskStatusUpdateEvent);
    ArtifactUpdate(TaskArtifactUpdateEvent);
}

/// A message of the other agent.
pub fn says(id: &str, text: &str) -> Message {
    says_parts(id, vec![Part::text(text)])
}

/// A message of the other agent with these parts.
pub fn says_parts(id: &str, parts: Vec<Part>) -> Message {
    Message {
        message_id: id.to_owned(),
        ..Message::new(Role::Agent, parts)
    }
}

/// A state, perhaps with a message.
pub fn status(state: TaskState, message: Option<Message>) -> TaskStatus {
    TaskStatus {
        state,
        message,
        timestamp: None,
    }
}

/// A task without contents.
pub fn task(id: &str, context_id: &str, state: TaskState) -> Task {
    Task {
        id: id.to_owned(),
        context_id: context_id.to_owned(),
        status: status(state, None),
        artifacts: None,
        history: None,
        metadata: None,
    }
}

/// A completed task with artifacts of an id and a text.
pub fn done(id: &str, artifacts: &[(&str, &str)]) -> Task {
    let artifacts = artifacts
        .iter()
        .map(|(id, text)| artifact(id, vec![Part::text(*text)]))
        .collect();
    Task {
        artifacts: Some(artifacts),
        ..task(id, "test-context", TaskState::Completed)
    }
}

/// A task that is not at its end and says something.
pub fn doing(id: &str, context_id: &str, state: TaskState, text: &str) -> Task {
    let mut task = task(id, context_id, state);
    task.status.message = Some(says(&new_message_id(), text));
    task
}

/// An artifact.
pub fn artifact(id: &str, parts: Vec<Part>) -> Artifact {
    Artifact {
        artifact_id: id.to_owned(),
        name: None,
        description: None,
        parts,
        metadata: None,
        extensions: None,
    }
}

/// A part of an artifact in a stream.
pub fn chunk(task_id: &str, id: &str, part: Part, append: bool) -> TaskArtifactUpdateEvent {
    TaskArtifactUpdateEvent {
        task_id: task_id.to_owned(),
        context_id: "ctx".to_owned(),
        artifact: artifact(id, vec![part]),
        append: Some(append),
        last_chunk: None,
        metadata: None,
    }
}

/// A new state in a stream.
pub fn changed(task_id: &str, state: TaskState, message: Option<Message>) -> TaskStatusUpdateEvent {
    TaskStatusUpdateEvent {
        task_id: task_id.to_owned(),
        context_id: "ctx".to_owned(),
        status: status(state, message),
        metadata: None,
    }
}

/// Metadata of the protocol.
pub fn metadata(json: Value) -> Option<std::collections::HashMap<String, Value>> {
    serde_json::from_value(json).unwrap()
}

/// A run that does not wait for a task.
pub fn background(input: impl IntoMessages) -> RunRequest {
    let mut request = RunRequest::new(input);
    let switch = ("background".to_owned(), json!(true));
    request.options.extra.extend([switch]);
    request
}

/// A run that follows a task.
pub fn follow(task_id: &str) -> RunRequest {
    RunRequest {
        options: ChatOptions {
            continuation_token: Some(token(task_id)),
            ..ChatOptions::default()
        },
        ..RunRequest::default()
    }
}

/// The token of a task.
pub fn token(task_id: &str) -> ContinuationToken {
    let (task_id, context_id) = (task_id.to_owned(), "ctx".to_owned());
    TaskToken {
        task_id,
        context_id,
    }
    .into()
}

/// The JSON of a token.
pub fn token_json(token: Option<&ContinuationToken>) -> Value {
    token.map_or(Value::Null, |token| token.0.clone().into())
}

/// The same run in a session.
pub fn within(session: &Session, input: impl IntoMessages) -> RunRequest {
    RunRequest {
        session: Some(session.clone()),
        ..RunRequest::new(input)
    }
}

type Outcome<T> = agent_framework_core::types::Result<T>;

/// Asks for the whole answer.
pub async fn try_whole(agent: &A2AAgent, request: RunRequest) -> Outcome<AgentResponse> {
    let request = RunRequest {
        delivery: Delivery::Whole,
        ..request
    };
    in_time(agent.respond(request).finish()).await
}

/// Asks for the whole answer.
pub async fn whole(agent: &A2AAgent, request: RunRequest) -> AgentResponse {
    try_whole(agent, request).await.unwrap()
}

/// Asks for a stream, and gives its updates and the answer.
pub async fn streamed(
    agent: &A2AAgent,
    request: RunRequest,
) -> (Vec<AgentResponseUpdate>, AgentResponse) {
    let mut stream = agent.respond(request);
    let mut updates = Vec::new();
    in_time(async {
        while let Some(update) = stream.next().await {
            updates.push(update.unwrap());
        }
        (updates, stream.finish().await.unwrap())
    })
    .await
}

/// No test waits longer than this.
pub async fn in_time<F: IntoFuture>(work: F) -> F::Output {
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, work).await.expect("too slow")
}

/// The JSON properties of an answer under a key.
pub fn property(properties: &JsonMap, path: &str) -> Value {
    let all = Value::Object(properties.clone());
    all.pointer(path).cloned().unwrap_or(Value::Null)
}

/// A message of a person with these contents.
pub fn user(contents: Vec<agent_framework_core::types::Content>) -> OwnMessage {
    OwnMessage::new(agent_framework_core::types::Role::USER, contents)
}
