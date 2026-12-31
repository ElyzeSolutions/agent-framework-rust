//! Answers the calls of the protocol.

use std::sync::Arc;

use a2a::{
    A2AError, AgentCard, CancelTaskRequest, DeleteTaskPushNotificationConfigRequest,
    GetExtendedAgentCardRequest, GetTaskPushNotificationConfigRequest, GetTaskRequest,
    ListTaskPushNotificationConfigsRequest, ListTaskPushNotificationConfigsResponse,
    ListTasksRequest, ListTasksResponse, Role, SendMessageConfiguration, SendMessageRequest,
    SendMessageResponse, StreamResponse, SubscribeToTaskRequest, Task, TaskPushNotificationConfig,
};
use a2a_server::{RequestHandler, ServiceParams};
use agent_framework_core::StopToken;
use agent_framework_core::telemetry::log_text;
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tracing::Instrument as _;

use super::events::{TaskPlace, new_id};
use super::executor::StopAtDrop;
use super::pace::{Reader, read_ahead};
use super::run::{Order, answer};
use super::server::{A2AServer, Answers, Tasks, Worker};

/// What the server tells the executor beside the message. The names have spaces, so no header of a caller can have them.
pub(super) struct Hints {
    /// The caller reads a stream, or it comes back later and wants to see how far the task is.
    pub streamed: Option<bool>,
    pub configuration: Option<SendMessageConfiguration>,
}

const STREAMED: &str = "agent framework: streamed";
const CONFIGURATION: &str = "agent framework: configuration";
const READER: &str = "agent framework: reader";

/// The name of the stream that reads this run.
pub(super) fn reader_of(params: &ServiceParams) -> Option<&str> {
    params.get(READER)?.first().map(String::as_str)
}

impl Hints {
    pub(super) fn read(params: &ServiceParams) -> Self {
        let first = |name: &str| params.get(name).and_then(|values| values.first());
        let configuration = first(CONFIGURATION);
        Self {
            streamed: first(STREAMED).map(|value| value == "true"),
            configuration: configuration.and_then(|json| serde_json::from_str(json).ok()),
        }
    }

    fn add(params: &ServiceParams, request: &SendMessageRequest, streamed: bool) -> ServiceParams {
        let mut params = params.clone();
        let configuration = request.configuration.as_ref();
        let returns = configuration.and_then(|one| one.return_immediately) == Some(true);
        let streamed = (streamed || returns).to_string();
        params.insert(STREAMED.to_owned(), vec![streamed]);
        if let Some(json) = configuration.and_then(|one| serde_json::to_string(one).ok()) {
            params.insert(CONFIGURATION.to_owned(), vec![json]);
        }
        params
    }
}

pub(super) type Events = BoxStream<'static, Result<StreamResponse, A2AError>>;

/// The rest of the answer, with something that lives as long.
pub(super) fn keeping<T: Send + 'static>(events: Events, kept: T) -> Events {
    let state = (events, kept);
    stream::unfold(state, |mut state| async move {
        let event = state.0.next().await?;
        Some((event, state))
    })
    .boxed()
}

impl Tasks {
    /// A reader for the run of a request, and the headers that tell the run about it.
    fn reader(&self, mut params: ServiceParams) -> (ServiceParams, Reader) {
        let name = new_id();
        params.insert(READER.to_owned(), vec![name.clone()]);
        (params, self.paces.join(name))
    }
}

impl A2AServer {
    /// True when this message gets a message as the answer, and no task.
    async fn wants_message(&self, request: &SendMessageRequest) -> Result<bool, A2AError> {
        let configuration = request.configuration.as_ref();
        if configuration.is_some_and(|one| one.task_push_notification_config.is_some()) {
            // The SDK looks at it only after it made the task, and nobody would work on that task.
            return Err(A2AError::push_notification_not_supported());
        }
        let message = &request.message;
        let task_id = message.task_id.as_deref().unwrap_or_default();
        match &self.0.answers {
            Answers::Tasks => Ok(false),
            Answers::Messages => {
                let refers = message.reference_task_ids.as_ref();
                if !task_id.is_empty() || refers.is_some_and(|ids| !ids.is_empty()) {
                    return Err(no_tasks());
                }
                Ok(true)
            }
            // A task that is there goes on.
            Answers::Decide(_) if !task_id.is_empty() => Ok(false),
            Answers::Decide(decide) => decide(request).await.map(|is_task| !is_task),
        }
    }

    /// The tasks of the caller, when there are any.
    fn of_caller(&self, params: &ServiceParams) -> Result<Arc<Tasks>, A2AError> {
        let caller = self.caller(params)?;
        match self.0.answers {
            Answers::Messages => Err(no_tasks()),
            Answers::Tasks | Answers::Decide(_) => Ok(self.tasks(caller)),
        }
    }

    /// Runs the agent without a task.
    async fn message(
        &self,
        caller: Option<String>,
        request: SendMessageRequest,
    ) -> Result<a2a::Message, A2AError> {
        if request.message.role != Role::User {
            let text = "client messages must have role ROLE_USER";
            return Err(A2AError::invalid_params(text));
        }
        self.check_modes(&request.message)?;
        let context_id = request.message.context_id.clone();
        let context_id = context_id
            .filter(|id| !id.is_empty())
            .unwrap_or_else(new_id);
        let order = Order {
            place: TaskPlace {
                task_id: String::new(),
                context_id,
            },
            message: request.message,
            is_new: true,
            streamed: None,
            configuration: request.configuration,
            metadata: request.metadata,
            caller,
        };
        let Worker::Agent(executor) = self.0.worker.clone() else {
            let text = "This agent answers only with tasks.";
            return Err(A2AError::unsupported_operation(text));
        };
        let stop = StopToken::new();
        // The caller can go away. Then the agent stops, and its session is still saved.
        let _stop = StopAtDrop(stop.clone());
        let run = async move { answer(&executor.0.settings, order, stop).await };
        let ended = tokio::spawn(run.in_current_span()).await;
        ended.unwrap_or_else(|error| {
            tracing::error!(error = %log_text(&error), "the agent stopped in the middle of its work");
            Err(A2AError::internal("the agent failed"))
        })
    }
}

fn no_tasks() -> A2AError {
    A2AError::unsupported_operation("Task operations are not supported by the message-only server.")
}

#[async_trait::async_trait]
impl RequestHandler for A2AServer {
    async fn send_message(
        &self,
        params: &ServiceParams,
        request: SendMessageRequest,
    ) -> Result<SendMessageResponse, A2AError> {
        let caller = self.caller(params)?;
        if self.wants_message(&request).await? {
            let message = self.message(caller, request).await?;
            return Ok(SendMessageResponse::Message(message));
        }
        let tasks = self.tasks(caller);
        let (params, reader) = tasks.reader(Hints::add(params, &request, false));
        let work = tasks.handler.send_message(&params, request);
        reader.follow(work).await
    }

    async fn send_streaming_message(
        &self,
        params: &ServiceParams,
        request: SendMessageRequest,
    ) -> Result<Events, A2AError> {
        let caller = self.caller(params)?;
        self.check_streaming()?;
        if self.wants_message(&request).await? {
            let message = self.message(caller, request).await?;
            return Ok(stream::iter([Ok(StreamResponse::Message(message))]).boxed());
        }
        let tasks = self.tasks(caller);
        let (params, reader) = tasks.reader(Hints::add(params, &request, true));
        let events = tasks
            .handler
            .send_streaming_message(&params, request)
            .await?;
        Ok(read_ahead(events, reader, tasks, self.0.waiting_bytes))
    }

    async fn get_task(
        &self,
        params: &ServiceParams,
        request: GetTaskRequest,
    ) -> Result<Task, A2AError> {
        let tasks = self.of_caller(params)?;
        tasks.handler.get_task(params, request).await
    }

    async fn list_tasks(
        &self,
        params: &ServiceParams,
        request: ListTasksRequest,
    ) -> Result<ListTasksResponse, A2AError> {
        let tasks = self.of_caller(params)?;
        tasks.handler.list_tasks(params, request).await
    }

    async fn cancel_task(
        &self,
        params: &ServiceParams,
        request: CancelTaskRequest,
    ) -> Result<Task, A2AError> {
        let tasks = self.of_caller(params)?;
        tasks.handler.cancel_task(params, request).await
    }

    async fn subscribe_to_task(
        &self,
        params: &ServiceParams,
        request: SubscribeToTaskRequest,
    ) -> Result<Events, A2AError> {
        let tasks = self.of_caller(params)?;
        let reader = tasks.paces.join(request.id.clone());
        let events = tasks.handler.subscribe_to_task(params, request).await?;
        Ok(read_ahead(events, reader, tasks, self.0.waiting_bytes))
    }

    async fn create_push_config(
        &self,
        _: &ServiceParams,
        _: TaskPushNotificationConfig,
    ) -> Result<TaskPushNotificationConfig, A2AError> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn get_push_config(
        &self,
        _: &ServiceParams,
        _: GetTaskPushNotificationConfigRequest,
    ) -> Result<TaskPushNotificationConfig, A2AError> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn list_push_configs(
        &self,
        _: &ServiceParams,
        _: ListTaskPushNotificationConfigsRequest,
    ) -> Result<ListTaskPushNotificationConfigsResponse, A2AError> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn delete_push_config(
        &self,
        _: &ServiceParams,
        _: DeleteTaskPushNotificationConfigRequest,
    ) -> Result<(), A2AError> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn get_extended_agent_card(
        &self,
        _: &ServiceParams,
        _: GetExtendedAgentCardRequest,
    ) -> Result<AgentCard, A2AError> {
        Err(A2AError::unsupported_operation(
            "the agent has no extended card",
        ))
    }
}
