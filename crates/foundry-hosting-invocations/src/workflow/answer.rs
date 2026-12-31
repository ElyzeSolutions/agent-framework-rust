//! The answer of a workflow to one request.

use std::sync::Arc;

use agent_framework_core::types::{Error, Result};
use agent_framework_foundry_hosting::{
    HostedWorkflowRun, RequestScope, TurnRequest, WorkflowTurn, log_failure,
};
use agent_framework_hosting::web::{events, json};
use axum::response::Response;
use futures_util::{Stream, StreamExt as _, stream};
use http::StatusCode;
use serde_json::{Value, json};

use super::Host;
use super::turn::{Item, Turn};
use crate::common::{Common, Invoke};
use crate::failure::Failure;
use crate::request::{InvocationRequest, Place, new_id};
use crate::routes::{done, event, silence};

/// A session has one conversation. Its name is the same as in Python.
const LINEAGE: &str = "invocations";

impl Invoke for Host {
    fn common(&self) -> &Common {
        &self.common
    }

    async fn answer(
        self: Arc<Self>,
        request: Arc<InvocationRequest>,
        place: Place,
    ) -> Result<Response, Failure> {
        let guard = self.common.turns.start_now(&place.id);
        let guard = guard.ok_or_else(Failure::locked)?;
        // The parser says whether the caller reads a stream, so each failure before its end is a whole answer.
        let (run, input) = tokio::select! {
            biased;
            _ = self.common.open.closing().stopped() => return Err(Failure::workflow()),
            ready = self.prepare(&request, &place) => ready?,
        };
        let is_stream = input.stream;
        let silence = silence(&self.common);
        let turn = Turn {
            host: self,
            request,
            run,
            input,
            guard,
        };
        if is_stream {
            return Ok(events(frames(turn, place.session), silence));
        }
        let output = whole(turn).await?;
        Ok(json(StatusCode::OK, &json!({"output": output})))
    }
}

impl Host {
    /// Builds the workflow, finds its state and reads the request. Nothing is taken and nothing runs.
    async fn prepare(
        &self,
        request: &Arc<InvocationRequest>,
        place: &Place,
    ) -> Result<(HostedWorkflowRun, WorkflowTurn), Failure> {
        let refused = |what: &str, error: &Error| {
            Failure::of_refusal(error).unwrap_or_else(|| {
                log_failure(&self.common.settings.telemetry, what, error);
                Failure::preparation()
            })
        };
        let workflow = self.workflow.resolve(request).await;
        let workflow = workflow.map_err(|error| refused("The workflow factory failed", &error))?;
        let run = self.load(workflow, request, place).await;
        let run = run.map_err(|error| {
            let what = "Failed to read the state of an Invocations workflow";
            self.failed(what, &error)
        })?;
        let input = (self.parse)(Arc::clone(request)).await;
        let input = input.map_err(|error| refused("Invocations input parser failed", &error))?;
        Ok((run, input))
    }

    async fn load(
        &self,
        workflow: agent_framework_workflows::Workflow,
        request: &InvocationRequest,
        place: &Place,
    ) -> Result<HostedWorkflowRun> {
        let context = &request.context;
        let scope = match &place.scope {
            Some(scope) => scope.clone(),
            None => RequestScope::new(&self.common.config.now(), context, Some(&place.session))?,
        };
        // The service gives each call an id, and the same one when it sends the call again.
        let call = context.call_id.as_ref().map(|id| id.as_str().to_owned());
        let turn = TurnRequest {
            response_id: call.filter(|id| !id.is_empty()).unwrap_or_else(new_id),
            lineage_id: Some(LINEAGE.to_owned()),
            replays_finished: true,
            ..TurnRequest::default()
        };
        self.states.prepare(workflow, &scope, context, &turn).await
    }

    /// The failure of a run or of a store. The text of a conflict or of a refusal is for the caller, so only the others are news.
    pub(super) fn failed(&self, what: &str, error: &Error) -> Failure {
        let failure = Failure::of_workflow(error);
        if failure.is_server() {
            log_failure(&self.common.settings.telemetry, what, error);
        }
        failure
    }
}

async fn whole(turn: Turn) -> Result<Vec<Value>, Failure> {
    let host = Arc::clone(&turn.host);
    let mut work = turn.start();
    let mut output = Vec::new();
    while let Some(item) = work.next().await {
        match item {
            Ok(Item::Frame(frame)) => output.push(frame),
            Ok(Item::End(end)) => return end.map(|()| output),
            Err(error) => return Err(host.failed(FAILED, &error)),
        }
    }
    Err(Failure::workflow())
}

const FAILED: &str = "Invocations workflow failed";

/// The events of a turn. Nothing starts before the first read.
fn frames(turn: Turn, session: Arc<str>) -> impl Stream<Item = String> + Send + 'static {
    let span = tracing::Span::current();
    let host = Arc::clone(&turn.host);
    let work = stream::once(async move { span.in_scope(|| turn.start()) }).flatten();
    work.map(move |item| match item {
        Ok(Item::Frame(frame)) => {
            let name = frame.get("type").and_then(Value::as_str);
            event(name.unwrap_or("output"), &frame)
        }
        Ok(Item::End(Ok(()))) => done(&session),
        Ok(Item::End(Err(failure))) => failure.to_event(),
        Err(error) => host.failed(FAILED, &error).to_event(),
    })
}
