//! The routes of a workflow: start, status and the answer to a question.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::backend::OrchestrationInfo;
use agent_framework_durable::names::orchestration_name;
use agent_framework_durable::{Backend, WorkflowClient};
use http::StatusCode;

use super::AppHandler;
use super::owner::parts_of;
use super::run::random_id;
use crate::answer::{WorkflowReply, delivered, status};
use crate::app::{HostedWorkflow, Route};
use crate::request::{answer_of, workflow_format};
use crate::routes::WorkflowRoutes;
use crate::{HttpReply, HttpRequest, RequestError, WorkflowCall};

const INSTANCE: &str = "instanceId";
const REQUEST: &str = "requestId";

impl AppHandler {
    /// Answers a request to start a workflow: `workflow/{name}/run`.
    ///
    /// The status is 202 with the addresses of the run, or 200 with its outputs when the caller waits and the run ends in time. A run that
    /// failed is an answer with the status 200, too. The id of a run is the `runId` of the caller, or a random one. The same `runId` a
    /// second time gives the status 409, so a request that comes twice starts one run.
    ///
    /// With [`AppSettings::owner`](crate::AppSettings::owner) the id of the run has a mark of its caller at its end, and only this caller
    /// can use it.
    pub async fn start_workflow(
        &self,
        workflow: &str,
        backend: Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> HttpReply {
        let reply = WorkflowReply {
            format: workflow_format(request),
        };
        let started = self.start_run(workflow, &backend, request, reply);
        let done = started.await;
        done.unwrap_or_else(|error| reply.refused(&error))
    }

    async fn start_run(
        &self,
        workflow: &str,
        backend: &Arc<dyn Backend>,
        request: &HttpRequest,
        reply: WorkflowReply,
    ) -> Result<HttpReply, RequestError> {
        let hosted = self.known_workflow(workflow)?;
        let call = WorkflowCall::read(request, self.0.settings.body_limit)?;
        let wanted = call.run_id.clone().unwrap_or_else(random_id);
        let id = self.run_id(&wanted, || parts_of(request))?;
        if call.run_id.is_some() && id.len() > WorkflowCall::LONGEST_RUN_ID {
            let room = WorkflowCall::LONGEST_RUN_ID + wanted.len() - id.len();
            return Err(RequestError::new(format!(
                "'runId' must have at most {room} characters in this app."
            )));
        }
        let client = self.client_of(hosted, Arc::clone(backend))?;
        if let Err(error) = client.start_as(&id, call.input).await {
            // The scheduler does not say why it refused the start.
            if call.run_id.is_some() && matches!(backend.run(&id).await, Ok(Some(_))) {
                return Err(RequestError::with_status(
                    "A run with this 'runId' is there already.",
                    StatusCode::CONFLICT,
                ));
            }
            return Err(failed(&error));
        }
        // From here on no problem may look like a start that failed: the caller would start the workflow again.
        if let Some(wait) = call.wait {
            let mut polling = self.0.settings.polling;
            polling.limit = wait;
            let end = client.with_polling(polling).outputs(&id).await;
            if let Err(error) = end {
                tracing::debug!(kind = ?error.kind(), "a caller waited for a workflow without outputs");
            }
            let state = backend.run(&id).await.ok().flatten();
            if let Some(state) = state.filter(|state| state.phase.is_final()) {
                return Ok(reply.finished(&state));
            }
        }
        let routes = WorkflowRoutes::of_request(&request.url, &hosted.name);
        Ok(reply.accepted(&hosted.name, &id, &routes))
    }

    /// Answers a request for the status of a run: `workflow/{name}/status/{instanceId}`.
    ///
    /// A run that is not there, one of another workflow and one of another caller all give the same status 404.
    pub async fn workflow_status(
        &self,
        workflow: &str,
        backend: Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> HttpReply {
        let status = self.status_of_run(workflow, &backend, request).await;
        status.unwrap_or_else(|error| HttpReply::error(&error))
    }

    async fn status_of_run(
        &self,
        workflow: &str,
        backend: &Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> Result<HttpReply, RequestError> {
        let hosted = self.known_workflow(workflow)?;
        let id = value(request, INSTANCE);
        let id = id.ok_or_else(|| RequestError::new("Instance ID is required"))?;
        let (state, client) = self.known_run(hosted, backend, id, request).await?;
        let mut open = Vec::new();
        if !state.phase.is_final() {
            open = client
                .requests(&state.id)
                .await
                .map_err(|error| failed(&error))?;
        }
        let routes = WorkflowRoutes::of_request(&request.url, &hosted.name);
        Ok(status(&state, &open, &routes))
    }

    /// Gives the answer of a person to a run: `workflow/{name}/respond/{instanceId}/{requestId}`. The body is the answer as JSON.
    ///
    /// The status 200 says that the run gets the answer. The run itself decides: the first answer that fits an open question counts, and
    /// all others change nothing. An answer to a question that the run did not ask yet waits for the question, as in Python, but not when
    /// its id is a random one.
    pub async fn answer_workflow(
        &self,
        workflow: &str,
        backend: Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> HttpReply {
        let done = self.answer_run(workflow, &backend, request).await;
        done.unwrap_or_else(|error| HttpReply::error(&error))
    }

    async fn answer_run(
        &self,
        workflow: &str,
        backend: &Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> Result<HttpReply, RequestError> {
        let hosted = self.known_workflow(workflow)?;
        let ids = value(request, INSTANCE).zip(value(request, REQUEST));
        let (id, question) =
            ids.ok_or_else(|| RequestError::new("Instance ID and Request ID are required."))?;
        let (state, client) = self.known_run(hosted, backend, id, request).await?;
        if state.phase.is_final() {
            return Err(RequestError::with_status(
                "Workflow instance has a terminal runtime status",
                StatusCode::CONFLICT,
            ));
        }
        let answer = answer_of(request, self.0.settings.body_limit)?;
        let gone = || RequestError::with_status("Pending request not found", StatusCode::NOT_FOUND);
        if is_message_id(question) {
            let open = client.requests(&state.id).await;
            let open = open.map_err(|error| failed(&error))?;
            if !open.iter().any(|one| one.request_id == question) {
                return Err(gone());
            }
        }
        let sent = client.answer(&state.id, question, answer).await;
        sent.map_err(|error| match error.kind() {
            ErrorKind::InvalidValue => gone(),
            _ => failed(&error),
        })?;
        Ok(delivered(id, question))
    }

    pub(super) async fn workflow_route(
        &self,
        workflow: &str,
        route: Route,
        backend: Arc<dyn Backend>,
        request: &HttpRequest,
    ) -> HttpReply {
        match route {
            Route::Start => self.start_workflow(workflow, backend, request).await,
            Route::Status => self.workflow_status(workflow, backend, request).await,
            Route::Respond => self.answer_workflow(workflow, backend, request).await,
        }
    }

    /// A client of a workflow of the app, with the version for new runs. It does not know who asks: your program checks the right of a
    /// person to a run before it uses this client. Give its `answer` only the id of a question from its `requests`: in this host, an id
    /// from outside can be the one of a message between the run and an agent.
    ///
    /// # Errors
    ///
    /// The app has no such workflow.
    pub fn workflow_client(
        &self,
        workflow: &str,
        backend: Arc<dyn Backend>,
    ) -> agent_framework_core::types::Result<WorkflowClient> {
        let hosted = self.known_workflow(workflow)?;
        Ok(self.client_of(hosted, backend)?)
    }

    pub(super) fn client_of(
        &self,
        hosted: &HostedWorkflow,
        backend: Arc<dyn Backend>,
    ) -> Result<WorkflowClient, RequestError> {
        let client = WorkflowClient::new(backend, hosted.name.as_str());
        let client = client.map_err(|error| failed(&error))?;
        Ok(client
            .with_version(hosted.version.as_str())
            .with_address(self.0.settings.address_version)
            .with_polling(self.0.settings.polling))
    }

    pub(super) fn known_workflow(&self, name: &str) -> Result<&HostedWorkflow, RequestError> {
        let found = self.0.workflows.get(&name.to_lowercase());
        found.ok_or_else(|| {
            RequestError::with_status("The app has no such workflow.", StatusCode::NOT_FOUND)
        })
    }

    /// The state of a run of this caller and this workflow, with a client for it. The scheduler finds each run of the hub, also the ones of other programs.
    async fn known_run(
        &self,
        hosted: &HostedWorkflow,
        backend: &Arc<dyn Backend>,
        id: &str,
        request: &HttpRequest,
    ) -> Result<(OrchestrationInfo, WorkflowClient), RequestError> {
        let id = self.run_id(id, || parts_of(request))?;
        let state = if WorkflowCall::is_run_id(&id) {
            let state = backend.run(&id).await;
            state.map_err(|error| failed(&error))?
        } else {
            None
        };
        for &one in &hosted.generations {
            let name = orchestration_name(&hosted.name, one);
            let name = name.map_err(|error| failed(&error))?;
            if let Some(state) = state
                .as_ref()
                .filter(|state| state.name.eq_ignore_ascii_case(&name))
            {
                let client = self.client_of(hosted, Arc::clone(backend))?;
                return Ok((state.clone(), client.with_address(one)));
            }
        }
        Err(RequestError::with_status(
            "Instance not found",
            StatusCode::NOT_FOUND,
        ))
    }
}

/// The question has the form of an id that the scheduler gives to a message.
///
/// The answer of an agent comes to a run as an event with such an id as its name. So an event with this name from a caller would be the
/// answer of the agent. The random id of a question has this form too, but nobody can know it before the question is open.
fn is_message_id(question: &str) -> bool {
    let id = question.rsplit('~').next().unwrap_or_default();
    let parts = id.split('-').map(str::len);
    parts.eq([8, 4, 4, 4, 12])
        && id
            .chars()
            .all(|sign| sign == '-' || sign.is_ascii_hexdigit())
}

/// A value of the route that has a text.
fn value<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    let value = request.route.get(name).map(String::as_str);
    value.filter(|value| !value.is_empty())
}

/// An error with a text for the caller, and nothing that the scheduler said.
pub(super) fn failed(error: &Error) -> RequestError {
    tracing::warn!(kind = ?error.kind(), "a request to a workflow failed");
    match error.kind() {
        ErrorKind::InvalidValue => RequestError::new("The request is not valid."),
        _ => super::unreachable("workflow"),
    }
}
