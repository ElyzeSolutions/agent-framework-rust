//! The spans of a workflow. Without telemetry, or without a reader of the spans, they cost almost nothing.

use agent_framework_core::Values;
use agent_framework_core::telemetry::{SPAN_EVENTS, Telemetry, TraceContext, error_name, names};
use agent_framework_core::types::{Error, Result};
use agent_framework_telemetry::TelemetryConversation;
use tracing::field::Empty;
use tracing::{Instrument as _, Span};

use crate::{
    DataValue, DeliveryStatus, EdgeGroup, Executor, MessageKind, Workflow, WorkflowMessage,
};

/// The kinds of spans of a workflow, see [`WorkflowBuilder::hide_span`](crate::WorkflowBuilder::hide_span).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WorkflowSpan {
    /// `workflow.build`: the check of the graph.
    Build,
    /// `invoke_workflow`: a run. The other spans of the run are inside of it.
    Run,
    /// `executor.process`: an executor handles a message.
    Executor,
    /// `edge_group.process`: a group of edges chooses who gets a message.
    EdgeGroup,
    /// `message.send`: an executor sends a message. Without it the later spans have no link to their sender.
    Message,
}

/// The kinds of spans that a workflow does not tell.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Hidden(u8);

impl Hidden {
    pub(crate) const fn with(self, kind: WorkflowSpan) -> Self {
        Self(self.0 | 1 << kind as u8)
    }

    const fn has(self, kind: WorkflowSpan) -> bool {
        self.0 & 1 << kind as u8 != 0
    }
}

/// Opens the spans of one workflow.
#[derive(Clone, Copy)]
pub(crate) struct Spans<'a> {
    telemetry: &'a Telemetry,
    hidden: Hidden,
}

impl<'a> Spans<'a> {
    pub(crate) const fn new(telemetry: &'a Telemetry, hidden: Hidden) -> Self {
        Self { telemetry, hidden }
    }

    fn open(self, kind: WorkflowSpan, span: impl FnOnce() -> Span) -> Work {
        if !self.telemetry.is_on() || self.hidden.has(kind) {
            return Work(None);
        }
        let span = span();
        let is_read = !span.is_disabled();
        Work(is_read.then(|| (span, self.telemetry.clone())))
    }

    /// The build of a workflow with this name.
    pub(crate) fn build(self) -> Work {
        let work = self.open(WorkflowSpan::Build, || {
            tracing::info_span!(
                "workflow.build",
                otel.kind = "internal",
                otel.status_code = Empty,
                otel.status_description = Empty,
                workflow.id = Empty,
                workflow.definition = Empty,
                workflow_builder.name = Empty,
                workflow_builder.description = Empty,
                error.type = Empty,
            )
        });
        work.event("build.started");
        work
    }

    /// A run. Only a name that the program gave counts: a random one would make a new span name for each workflow.
    pub(crate) fn run(
        self,
        id: Option<&str>,
        name: Option<&str>,
        description: Option<&str>,
        values: &Values,
    ) -> Work {
        let name = name.filter(|name| !name.trim().is_empty());
        let conversation = values.get().map(TelemetryConversation::as_str);
        let conversation = conversation.filter(|id| !id.trim().is_empty());
        let work = self.open(WorkflowSpan::Run, || {
            // Safe in a span: `map`, `conversation` and `filter` are the name, the id and the description that the program gave.
            tracing::info_span!(
                "invoke_workflow",
                otel.name = name.map(|name| format!("invoke_workflow {name}")),
                otel.kind = "internal",
                otel.status_code = Empty,
                otel.status_description = Empty,
                gen_ai.operation.name = names::operation::INVOKE_WORKFLOW,
                gen_ai.workflow.name = name,
                gen_ai.conversation.id = conversation,
                workflow.id = id,
                workflow.description = description.filter(|text| !text.is_empty()),
                error.type = Empty,
            )
        });
        work.event("workflow.started");
        work
    }

    /// The work of an executor on one message.
    pub(crate) fn executor(self, executor: &Executor, message: &WorkflowMessage) -> Work {
        let work = self.open(WorkflowSpan::Executor, || {
            // Safe in a span: `display` is the name of a type.
            tracing::info_span!(
                "executor.process",
                otel.name = format_args!("executor.process {}", executor.id()),
                otel.kind = "internal",
                otel.status_code = Empty,
                otel.status_description = Empty,
                executor.id = executor.id(),
                executor.type = executor.kind(),
                message.type = match message.kind {
                    MessageKind::Standard => "standard",
                    MessageKind::Response => "response",
                },
                message.payload_type = display(message.data.data_type()),
                error.type = Empty,
            )
        });
        work.link(&message.trace_contexts);
        work
    }

    /// The choice of a group of edges. The executors that get the message work outside of it.
    pub(crate) fn edge_group(self, group: &EdgeGroup, message: &WorkflowMessage) -> Work {
        let work = self.open(WorkflowSpan::EdgeGroup, || {
            tracing::info_span!(
                "edge_group.process",
                otel.name = format_args!("edge_group.process {}", group.kind_name()),
                otel.kind = "internal",
                otel.status_code = Empty,
                otel.status_description = Empty,
                edge_group.type = group.kind_name(),
                edge_group.id = group.id(),
                edge_group.delivered = Empty,
                edge_group.delivery_status = Empty,
                message.source_id = message.source_id.as_str(),
                message.target_id = message.target_id.as_deref(),
                error.type = Empty,
            )
        });
        work.link(&message.trace_contexts);
        work
    }

    /// Tells that an executor sends a message, and gives the place of the span for the message.
    pub(crate) fn send(self, data: &DataValue, target: Option<&str>) -> Vec<TraceContext> {
        let work = self.open(WorkflowSpan::Message, || {
            // Safe in a span: `display` is the name of a type, and `target` is the id of an executor.
            tracing::info_span!(
                "message.send",
                otel.kind = "producer",
                message.type = display(data.data_type()),
                message.destination_executor_id = target,
            )
        });
        let place = work.0.as_ref();
        let place = place.and_then(|(span, telemetry)| telemetry.sink().trace_context(span));
        place.into_iter().collect()
    }
}

/// One span, or nothing. It ends when the last clone of its span is gone.
pub(crate) struct Work(Option<(Span, Telemetry)>);

impl Work {
    /// The span, to enter it. Entering nothing changes nothing: the work then belongs to the span around it.
    pub(crate) fn span(&self) -> Span {
        let span = self.0.as_ref().map(|(span, _)| span.clone());
        span.unwrap_or_else(Span::none)
    }

    fn link(&self, earlier: &[TraceContext]) {
        if let Some((span, telemetry)) = &self.0
            && !earlier.is_empty()
        {
            let sink = telemetry.sink();
            for one in earlier {
                sink.link(span, one);
            }
        }
    }

    /// Writes an event without values on the span.
    pub(crate) fn event(&self, name: &str) {
        if let Some((span, _)) = &self.0 {
            tracing::info!(target: SPAN_EVENTS, parent: span, "{name}");
        }
    }

    /// Does work in the span. An error of the work is also on the span.
    pub(crate) async fn around<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let Some((span, _)) = &self.0 else {
            return work.await;
        };
        let result = work.instrument(span.clone()).await;
        if let Err(error) = &result {
            self.fail(error);
        }
        result
    }

    fn fail(&self, error: &Error) {
        if let Some((span, telemetry)) = &self.0 {
            telemetry.fail(span, &error_name(error), &error.to_string());
        }
    }

    /// The result of a build.
    pub(crate) fn built(&self, result: &Result<Workflow>) {
        let Some((span, telemetry)) = &self.0 else {
            return;
        };
        match result {
            Ok(workflow) => {
                span.record(names::WORKFLOW_ID, workflow.id());
                span.record(names::WORKFLOW_BUILDER_NAME, workflow.name());
                if let Some(text) = workflow.description().filter(|text| !text.is_empty()) {
                    // Safe in a span: `text` is a text of the program about its workflow.
                    span.record(names::WORKFLOW_BUILDER_DESCRIPTION, text);
                }
                if telemetry.sink().is_recording(span) {
                    let definition = workflow.to_json().to_string();
                    // Safe in a span: `definition` is how the program built the workflow.
                    span.record(names::WORKFLOW_DEFINITION, definition);
                }
                self.event("build.completed");
            }
            Err(error) => {
                let message = telemetry.is_sensitive().then(|| error.to_string());
                // Safe in a log: `message` is here only when the switch for private data is on.
                tracing::info!(
                    target: SPAN_EVENTS,
                    parent: span,
                    { build.error.type = error_name(error), build.error.message = message },
                    "build.error"
                );
                self.fail(error);
            }
        }
    }

    /// The error at the end of a run, or none.
    pub(crate) fn ended(&self, error: Option<&Error>) {
        let Some(error) = error else {
            self.event("workflow.completed");
            return;
        };
        if let Some((span, telemetry)) = &self.0 {
            let message = telemetry.is_sensitive().then(|| error.to_string());
            // Safe in a log: `message` is here only when the switch for private data is on.
            tracing::info!(
                target: SPAN_EVENTS,
                parent: span,
                { error.type = error_name(error), error.message = message },
                "workflow.error"
            );
        }
        self.fail(error);
    }

    /// What a group of edges did with a message.
    pub(crate) fn delivered(&self, status: DeliveryStatus) {
        if let Some((span, _)) = &self.0 {
            span.record(names::EDGE_GROUP_DELIVERED, status.is_delivered());
            span.record(names::EDGE_GROUP_DELIVERY_STATUS, status.as_str());
        }
    }
}
