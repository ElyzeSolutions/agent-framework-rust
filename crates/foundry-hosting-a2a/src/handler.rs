//! Checks the requests of the protocol before the SDK does its part.

use std::sync::Arc;

use agent_framework_a2a::protocol::{
    A2AError, AgentCard, CancelTaskRequest, DeleteTaskPushNotificationConfigRequest,
    GetExtendedAgentCardRequest, GetTaskPushNotificationConfigRequest, GetTaskRequest,
    ListTaskPushNotificationConfigsRequest, ListTaskPushNotificationConfigsResponse,
    ListTasksRequest, ListTasksResponse, SendMessageRequest, SendMessageResponse, StreamResponse,
    SubscribeToTaskRequest, Task, TaskPushNotificationConfig, TaskState, error_code,
};
use agent_framework_a2a::server::{RequestHandler, ServiceParams};
use agent_framework_a2a::{A2AServer, a2a_to_run};
use futures_util::stream::BoxStream;

use crate::FAILED;
use crate::caller::Caller;
use crate::executor::{Executor, is_waiting};
use crate::shared::{Job, Shared};
use crate::turn::BUSY;

const RUNNING: &str = "This task is still running and cannot be continued.";
const ONCE: &str =
    "A2A workflow hosting runs each task once. Send a new message without a task ID.";
const NOT_HERE: &str = "Only the replica running this task can cancel it.";

type Answer<T> = Result<T, A2AError>;

pub(crate) struct Handler {
    shared: Arc<Shared>,
    server: A2AServer,
}

impl Handler {
    pub(crate) fn new(shared: Arc<Shared>, card: AgentCard) -> Self {
        let (tasks, runs) = (shared.tasks.clone(), Arc::clone(&shared.runs));
        let owner = |params: &ServiceParams| {
            let caller = Caller::read(params);
            let caller = caller.ok_or_else(|| A2AError::internal(FAILED))?;
            Ok(caller.owner)
        };
        let server = A2AServer::with_executor(Executor(Arc::clone(&shared)))
            .isolate_by(owner)
            // Each request has an owner, so no caller ever gets the store of nobody.
            .task_store_for(move |owner| tasks.of(owner.unwrap_or_default(), &runs))
            .card(card)
            .build();
        Self { shared, server }
    }

    fn caller(&self, params: &ServiceParams, tenant: Option<&str>) -> Answer<Caller> {
        Caller::of_request(&self.shared.config.now(), params, tenant)
    }

    async fn load(&self, caller: &Caller, id: &str) -> Answer<(Task, Option<String>)> {
        let shared = &self.shared;
        let found = shared.tasks.load(&caller.owner, &shared.runs, id).await?;
        found.ok_or_else(|| A2AError::task_not_found(id))
    }

    /// Refuses a message before there is a task for it, because nobody could end that task.
    async fn message(
        &self,
        params: &ServiceParams,
        request: &mut SendMessageRequest,
    ) -> Answer<ServiceParams> {
        let mut caller = self.caller(params, request.tenant.as_deref())?;
        let message = &mut request.message;
        for id in [&mut message.task_id, &mut message.context_id] {
            *id = id.take().filter(|id| !id.is_empty());
        }
        if let Some(id) = &message.task_id {
            let (task, mark) = self.load(&caller, id).await?;
            if matches!(self.shared.job, Job::Workflow(_)) {
                return Err(A2AError::invalid_request(ONCE));
            }
            if is_running(&task.status.state) {
                return Err(A2AError::invalid_request(RUNNING));
            }
            caller.mark = mark;
            return Ok(caller.write(params));
        }
        a2a_to_run(message, Some(&self.shared.input_modes))
            .map_err(|error| A2AError::invalid_params(error.message()))?;
        if let Job::Agent(job) = &self.shared.job
            && let Some(id) = &message.context_id
            && job.turns.is_busy(&caller.conversation(id))
        {
            return Err(A2AError::invalid_request(BUSY));
        }
        Ok(caller.write(params))
    }
}

fn is_running(state: &TaskState) -> bool {
    matches!(state, TaskState::Submitted | TaskState::Working)
}

#[async_trait::async_trait]
impl RequestHandler for Handler {
    async fn send_message(
        &self,
        params: &ServiceParams,
        mut request: SendMessageRequest,
    ) -> Answer<SendMessageResponse> {
        let params = self.message(params, &mut request).await?;
        self.server.send_message(&params, request).await
    }

    async fn send_streaming_message(
        &self,
        params: &ServiceParams,
        mut request: SendMessageRequest,
    ) -> Answer<BoxStream<'static, Answer<StreamResponse>>> {
        let params = self.message(params, &mut request).await?;
        self.server.send_streaming_message(&params, request).await
    }

    async fn get_task(&self, params: &ServiceParams, request: GetTaskRequest) -> Answer<Task> {
        let caller = self.caller(params, request.tenant.as_deref())?;
        self.server.get_task(&caller.write(params), request).await
    }

    async fn list_tasks(
        &self,
        params: &ServiceParams,
        request: ListTasksRequest,
    ) -> Answer<ListTasksResponse> {
        let caller = self.caller(params, request.tenant.as_deref())?;
        self.server.list_tasks(&caller.write(params), request).await
    }

    /// A run ends its task itself, so that its last events and the end never cross. This waits for it.
    async fn cancel_task(
        &self,
        params: &ServiceParams,
        request: CancelTaskRequest,
    ) -> Answer<Task> {
        let caller = self.caller(params, request.tenant.as_deref())?;
        let (task, _) = self.load(&caller, &request.id).await?;
        let state = task.status.state;
        let run = self.shared.runs.get(&caller.owner, &request.id);
        if is_running(&state) {
            let run =
                run.ok_or_else(|| A2AError::new(error_code::TASK_NOT_CANCELABLE, NOT_HERE))?;
            run.cancel(caller.context.call_id.clone());
            run.until_over().await;
            let (task, _) = self.load(&caller, &request.id).await?;
            return match task.status.state {
                TaskState::Canceled => Ok(task),
                // The end of the run was faster.
                _ => Err(A2AError::task_not_cancelable(&request.id)),
            };
        }
        if let Some(run) = run.filter(|_| is_waiting(&state)) {
            // Its last event is in the store, so this takes no time.
            run.until_over().await;
        }
        self.server
            .cancel_task(&caller.write(params), request)
            .await
    }

    async fn subscribe_to_task(
        &self,
        params: &ServiceParams,
        request: SubscribeToTaskRequest,
    ) -> Answer<BoxStream<'static, Answer<StreamResponse>>> {
        let caller = self.caller(params, request.tenant.as_deref())?;
        let params = caller.write(params);
        self.server.subscribe_to_task(&params, request).await
    }

    async fn create_push_config(
        &self,
        _: &ServiceParams,
        _: TaskPushNotificationConfig,
    ) -> Answer<TaskPushNotificationConfig> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn get_push_config(
        &self,
        _: &ServiceParams,
        _: GetTaskPushNotificationConfigRequest,
    ) -> Answer<TaskPushNotificationConfig> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn list_push_configs(
        &self,
        _: &ServiceParams,
        _: ListTaskPushNotificationConfigsRequest,
    ) -> Answer<ListTaskPushNotificationConfigsResponse> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn delete_push_config(
        &self,
        _: &ServiceParams,
        _: DeleteTaskPushNotificationConfigRequest,
    ) -> Answer<()> {
        Err(A2AError::push_notification_not_supported())
    }

    async fn get_extended_agent_card(
        &self,
        _: &ServiceParams,
        _: GetExtendedAgentCardRequest,
    ) -> Answer<AgentCard> {
        Err(A2AError::extended_card_not_configured())
    }
}
