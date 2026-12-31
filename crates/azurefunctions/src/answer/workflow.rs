//! What a caller of a workflow gets.

use std::time::SystemTime;

use agent_framework_durable::backend::{OrchestrationInfo, RunPhase};
use agent_framework_workflows::{DataValue, RequestInfo};
use http::StatusCode;
use prost_types::Timestamp;
use serde_json::{Value, json};

use super::HttpReply;
use super::shown::shown;
use crate::routes::WorkflowRoutes;
use crate::{AnswerFormat, RequestError};

/// Makes the answers to one request that starts a workflow.
#[derive(Clone, Copy)]
pub(crate) struct WorkflowReply {
    pub(crate) format: AnswerFormat,
}

impl WorkflowReply {
    /// The run is there, and the caller does not wait for its end, or not any more.
    pub(crate) fn accepted(self, workflow: &str, id: &str, routes: &WorkflowRoutes) -> HttpReply {
        self.reply(
            StatusCode::ACCEPTED,
            || started_text(workflow, id),
            || {
                json!({
                    "instanceId": id,
                    "statusQueryGetUri": routes.status(id),
                    "respondUri": routes.respond_template(id),
                    "message": "Workflow started",
                })
            },
        )
    }

    /// The run ended while the caller waited.
    pub(crate) fn finished(self, state: &OrchestrationInfo) -> HttpReply {
        let phase = phase_name(state.phase);
        match state.phase {
            RunPhase::Completed => self.reply(
                StatusCode::OK,
                || outputs_text(state),
                || json!({"instanceId": state.id, "runtimeStatus": phase, "output": output(state)}),
            ),
            RunPhase::Failed => self.reply(
                StatusCode::OK,
                || failure_text(state),
                || {
                    json!({
                        "instanceId": state.id,
                        "runtimeStatus": phase,
                        "output": null,
                        "error": failure_text(state),
                    })
                },
            ),
            _ => self.refused(&RequestError::with_status(
                format!(
                    "Workflow orchestration '{}' ended with unexpected status '{}'.",
                    state.id, phase
                ),
                StatusCode::INTERNAL_SERVER_ERROR,
            )),
        }
    }

    /// The app refuses the request.
    pub(crate) fn refused(self, error: &RequestError) -> HttpReply {
        let text = || error.message().to_owned();
        self.reply(error.status(), text, || json!({"error": error.message()}))
    }

    fn reply(
        self,
        status: StatusCode,
        text: impl FnOnce() -> String,
        json: impl FnOnce() -> Value,
    ) -> HttpReply {
        match self.format {
            AnswerFormat::Json => HttpReply::json(status, &json()),
            AnswerFormat::Text => HttpReply::text(status, text()),
        }
    }
}

/// How far a run is, with its open questions.
pub(crate) fn status(
    state: &OrchestrationInfo,
    open: &[RequestInfo],
    routes: &WorkflowRoutes,
) -> HttpReply {
    let is_failed = state.phase == RunPhase::Failed;
    let mut body = json!({
        "instanceId": state.id,
        "runtimeStatus": phase_name(state.phase),
        "customStatus": state.status.clone().map(shown),
        "output": if is_failed { Value::Null } else { output(state) },
        "error": is_failed.then(|| failure_text(state)),
        "createdTime": state.created.map(time_text),
        "lastUpdatedTime": state.updated.map(time_text),
    });
    if let Some(body) = body.as_object_mut().filter(|_| !open.is_empty()) {
        let open = open.iter().map(|request| question(state, request, routes));
        body.insert("pendingHumanInputRequests".to_owned(), open.collect());
    }
    HttpReply::json(StatusCode::OK, &body)
}

fn question(state: &OrchestrationInfo, request: &RequestInfo, routes: &WorkflowRoutes) -> Value {
    json!({
        "requestId": request.request_id,
        "sourceExecutor": request.source_executor_id,
        "requestData": plain(&request.data),
        "requestType": request.data.data_type().to_string(),
        "responseType": request.response_type.to_string(),
        "respondUrl": routes.respond(&state.id, &request.request_id),
    })
}

/// The run gets the answer. It decides later whether the answer counts.
pub(crate) fn delivered(id: &str, request: &str) -> HttpReply {
    let body = json!({
        "message": "Response delivered successfully", "instanceId": id, "requestId": request,
    });
    HttpReply::json(StatusCode::OK, &body)
}

/// The text of a run that goes on.
pub(crate) fn started_text(workflow: &str, id: &str) -> String {
    format!("Workflow orchestration started for {workflow}. Orchestration runId: {id}")
}

/// The outputs as a text, each one on a line of its own. An output that is no text is JSON.
pub(crate) fn outputs_text(state: &OrchestrationInfo) -> String {
    let text = |value: Value| match value {
        Value::String(text) => text,
        other => other.to_string(),
    };
    match output(state) {
        Value::Array(outputs) => {
            let lines: Vec<String> = outputs.into_iter().map(text).collect();
            lines.join("\n")
        }
        Value::Null => String::new(),
        other => text(other),
    }
}

/// Why the run failed. The text comes from the workflow, and there is no trace of the code in it.
pub(crate) fn failure_text(state: &OrchestrationInfo) -> String {
    let text = state.failure.as_ref().map(|one| one.message.as_str());
    let text = text.filter(|text| !text.is_empty());
    text.unwrap_or("Unknown error").to_owned()
}

/// The outputs without the types that the workflow keeps with them. What is no list of outputs stays as it is, for example the reason of
/// somebody who ended the run.
fn output(state: &OrchestrationInfo) -> Value {
    let Some(output) = state.output.clone() else {
        return Value::Null;
    };
    match serde_json::from_value::<Vec<DataValue>>(output.clone()) {
        Ok(outputs) => outputs.iter().map(plain).collect(),
        Err(_) => shown(output),
    }
}

fn plain(value: &DataValue) -> Value {
    // It came as JSON from the scheduler, so it has a JSON form.
    shown(value.to_json().unwrap_or_default())
}

/// For example `2026-01-01T00:00:00+00:00`.
fn time_text(time: SystemTime) -> String {
    let text = Timestamp::from(time).to_string();
    let text = text.strip_suffix('Z').unwrap_or(&text);
    format!("{text}+00:00")
}

/// The name of the status, as the routes always had it.
fn phase_name(phase: RunPhase) -> &'static str {
    match phase {
        RunPhase::Pending => "Pending",
        RunPhase::Running => "Running",
        RunPhase::Suspended => "Suspended",
        RunPhase::Completed => "Completed",
        RunPhase::Failed => "Failed",
        RunPhase::Terminated => "Terminated",
        RunPhase::Cancelled => "Canceled",
        // A new one of the scheduler says nothing about an end.
        _ => "Unknown",
    }
}
