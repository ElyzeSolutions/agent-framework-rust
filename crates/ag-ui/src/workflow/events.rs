//! From the events of a workflow to the events of the protocol.

use std::collections::HashSet;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, JsonMap, Message,
};
use agent_framework_workflows::{
    DataType, DataValue, ErrorDetails, RequestInfo, RunState, WorkflowEvent,
};
use serde_json::{Value, json};

use super::outputs::{as_thought, events_in, text_of, workflow_contents};
use super::requests::{add_checkpoint, cards, json_of, workflow_interrupt};
use crate::emit::{EventWriter, custom, run_finished};
use crate::protocol::{Event, EventKind};
use crate::snapshots::run_started;

/// The only text of a failure that a client gets. The log has the rest.
const FAILED: &str = "Workflow execution failed.";

/// Turns the events of one run of a workflow into events for the screen.
///
/// - An output is text, calls and results of the assistant. An output in the middle is reasoning. All other outputs are a `CUSTOM`
///   event with the name `workflow_output`.
/// - An executor and a round are steps. An executor also has an activity with its state.
/// - A question is a call of the tool `request_info`, and an interrupt at the end of the run.
///
/// [`AgUiWorkflow`](crate::AgUiWorkflow) does all of this for a request. Use the writer when a program runs the workflow itself.
///
/// ```
/// use agent_framework_ag_ui::WorkflowWriter;
/// use agent_framework_workflows::{DataValue, WorkflowEvent};
///
/// let mut writer = WorkflowWriter::new("run-1", "thread-1");
/// let output = WorkflowEvent::Output {
///     executor_id: "writer".into(),
///     data: DataValue::new("Hello".to_owned()),
/// };
/// let mut events = writer.write(&output);
/// events.extend(writer.finish(&[], None));
/// let names: Vec<_> = events.iter().map(|event| event.type_name()).collect();
/// assert_eq!(
///     names,
///     ["RUN_STARTED", "TEXT_MESSAGE_START", "TEXT_MESSAGE_CONTENT", "TEXT_MESSAGE_END", "RUN_FINISHED"],
/// );
/// ```
#[derive(Debug)]
pub struct WorkflowWriter {
    run_id: String,
    thread_id: String,
    writer: EventWriter,
    /// The last text of the assistant. The same text again is only a repeat.
    last_text: Option<String>,
    /// The calls that the screen saw, and those with a result.
    called: HashSet<String>,
    answered: HashSet<String>,
    /// A failure of an executor that is not in the log yet.
    failure: Option<ErrorDetails>,
    is_started: bool,
    has_failed: bool,
}

impl WorkflowWriter {
    /// A writer for a new run.
    #[must_use]
    pub fn new(run_id: impl Into<String>, thread_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            thread_id: thread_id.into(),
            writer: EventWriter::new(),
            last_text: None,
            called: HashSet::new(),
            answered: HashSet::new(),
            failure: None,
            is_started: false,
            has_failed: false,
        }
    }

    /// Did the run fail? Then its last event is `RUN_ERROR`, and nothing more comes.
    #[must_use]
    pub const fn has_failed(&self) -> bool {
        self.has_failed
    }

    /// The events for one event of the workflow. `RUN_STARTED` is the first one.
    pub fn write(&mut self, event: &WorkflowEvent) -> Vec<Event> {
        let mut events = Vec::new();
        if self.has_failed {
            return events;
        }
        self.start(&mut events);
        match event {
            WorkflowEvent::Started => {}
            WorkflowEvent::Failed { details } => {
                let mut details = details.clone();
                let before = self.failure.take().and_then(|failure| failure.executor_id);
                details.executor_id = details.executor_id.or(before);
                log(&details);
                self.end_with_error(Some(&details.error_type), &mut events);
            }
            // The end of the stream ends the run, not the state: an event can still come.
            WorkflowEvent::Status { state } => {
                if matches!(
                    state,
                    RunState::Started | RunState::InProgress | RunState::InProgressPendingRequests
                ) {
                    events.push(custom("status", json!({"state": state})));
                }
            }
            WorkflowEvent::SuperstepStarted { iteration } => {
                events.extend(self.writer.close_text());
                events.push(step(format!("superstep:{iteration}"), true));
            }
            WorkflowEvent::SuperstepCompleted { iteration } => {
                events.push(step(format!("superstep:{iteration}"), false));
            }
            WorkflowEvent::ExecutorInvoked { executor_id, .. } => {
                events.extend(self.writer.close_text());
                events.push(step(executor_id.to_string(), true));
                events.push(self.activity(executor_id, "in_progress", None));
            }
            WorkflowEvent::ExecutorCompleted { executor_id, .. } => {
                events.push(step(executor_id.to_string(), false));
                events.push(self.activity(executor_id, "completed", None));
            }
            WorkflowEvent::ExecutorFailed {
                executor_id,
                details,
            } => {
                events.push(step(executor_id.to_string(), false));
                events.push(self.activity(executor_id, "failed", Some(&details.error_type)));
                let mut details = details.clone();
                details.executor_id = Some(executor_id.to_string());
                self.failure = Some(details);
            }
            WorkflowEvent::Request(request) => {
                self.close(&mut events);
                events.extend(cards(request));
            }
            WorkflowEvent::Output { data, .. } => self.output(data, false, &mut events),
            WorkflowEvent::Intermediate { data, .. } => self.output(data, true, &mut events),
            WorkflowEvent::Warning { message, .. } => {
                events.push(custom(event.name(), message.as_str()));
            }
            other => {
                let value = other.data().map_or(Value::Null, json_of);
                events.push(custom(other.name(), value));
            }
        }
        events
    }

    /// The end of a run that failed without an event. `code` is the kind of the error. A second failure gives nothing.
    pub fn fail(&mut self, code: &str) -> Vec<Event> {
        let mut events = Vec::new();
        if !self.has_failed {
            self.start(&mut events);
            self.end_with_error(Some(code), &mut events);
        }
        events
    }

    /// The end of a run that did not fail. `open` are the questions that wait for a person, and `checkpoint_id` is the checkpoint of
    /// this pause. After a failure it gives nothing.
    pub fn finish(&mut self, open: &[RequestInfo], checkpoint_id: Option<&str>) -> Vec<Event> {
        let mut events = Vec::new();
        if let Some(failure) = self.failure.take() {
            log(&failure);
        }
        if self.has_failed {
            return events;
        }
        self.start(&mut events);
        self.close(&mut events);
        let mut interrupts: Vec<JsonMap> = open.iter().filter_map(workflow_interrupt).collect();
        add_checkpoint(&mut interrupts, checkpoint_id);
        events.push(run_finished(&self.run_id, &self.thread_id, &interrupts));
        events
    }

    fn start(&mut self, events: &mut Vec<Event>) {
        if !std::mem::replace(&mut self.is_started, true) {
            events.push(run_started(&self.run_id, &self.thread_id));
        }
    }

    fn end_with_error(&mut self, code: Option<&str>, events: &mut Vec<Event>) {
        self.close(events);
        self.has_failed = true;
        let error = EventKind::RunError {
            message: FAILED.to_owned(),
            code: code.filter(|code| !code.is_empty()).map(str::to_owned),
        };
        events.push(error.into());
    }

    /// Closes everything that is open. A client refuses a question or an end in the middle of a text or a call.
    fn close(&mut self, events: &mut Vec<Event>) {
        events.extend(self.writer.close_reasoning());
        events.extend(self.writer.close_text());
        events.extend(self.writer.close_calls());
    }

    /// The state of an executor. The id has the length of the run id, so two pairs of ids never give the same text.
    fn activity(&self, executor_id: &str, status: &str, error_type: Option<&str>) -> Event {
        let run_id = &self.run_id;
        let mut content = json!({"executor_id": executor_id, "status": status});
        if let Some(error_type) = error_type
            && let Some(content) = content.as_object_mut()
        {
            let details = json!({"message": FAILED, "error_type": error_type});
            content.insert("details".to_owned(), details);
        }
        EventKind::ActivitySnapshot {
            message_id: format!("{}:{run_id}:executor:{executor_id}", run_id.chars().count()),
            activity_type: "executor".to_owned(),
            content,
            replace: None,
        }
        .into()
    }

    fn output(&mut self, output: &DataValue, is_thought: bool, events: &mut Vec<Event>) {
        if let Some(own) = events_in(output) {
            for event in own {
                self.pass(event, events);
            }
            return;
        }
        let name = match output.data_type() {
            DataType::Named(name) => name.as_ref(),
            _ => "",
        };
        if name == "agent_response_update"
            && let Some(update) = output.get::<AgentResponseUpdate>()
            && update
                .contents
                .iter()
                .all(|content| content.as_approval_request().is_some())
        {
            return;
        }
        if name == "agent_response"
            && let Some(answer) = output.get::<AgentResponse>()
        {
            for result in self.late_results(&answer) {
                self.write_content(&result, true, events);
            }
        }
        let Some(contents) = workflow_contents(output) else {
            events.push(custom("workflow_output", json_of(output)));
            return;
        };
        if is_thought {
            for content in contents {
                self.write_content(&as_thought(content), true, events);
            }
            return;
        }
        let text = text_of(&contents);
        let is_repeat = text.is_some() && text == self.last_text;
        for content in &contents {
            self.write_content(content, !is_repeat, events);
        }
        let open = Some(self.writer.text().trim()).filter(|text| !text.is_empty());
        if let Some(text) = open.map(str::to_owned).or(text) {
            self.last_text = Some(text);
        }
    }

    fn write_content(&mut self, content: &Content, with_text: bool, events: &mut Vec<Event>) {
        match &content.kind {
            ContentKind::FunctionCall(call) if !call.call_id.is_empty() => {
                self.called.insert(call.call_id.clone());
            }
            ContentKind::McpCall(call) => {
                self.called.insert(call.call_id.clone());
            }
            ContentKind::FunctionResult(result) => {
                self.answered.insert(result.call_id.clone());
            }
            ContentKind::McpResult(result) => {
                self.answered.insert(result.call_id.clone());
            }
            _ => {}
        }
        events.extend(self.writer.write_content(content, with_text));
    }

    /// Results in a whole answer for calls that the screen saw without a result. The last message of the assistant shows its own
    /// ones.
    fn late_results(&self, answer: &AgentResponse) -> Vec<Content> {
        let result_of = |content: &Content| {
            let result = content.as_function_result()?;
            Some(result.call_id.clone()).filter(|id| !id.is_empty())
        };
        let is_answer =
            |message: &&Message| message.role == "assistant" && !message.contents.is_empty();
        let last = answer.messages.iter().rfind(is_answer);
        let last = last.into_iter().flat_map(|message| &message.contents);
        let mut known: HashSet<String> = last.filter_map(result_of).collect();
        let contents = answer.messages.iter().flat_map(|message| &message.contents);
        contents
            .filter(|content| {
                result_of(content).is_some_and(|id| {
                    self.called.contains(&id) && !self.answered.contains(&id) && known.insert(id)
                })
            })
            .cloned()
            .collect()
    }

    /// An event of the program goes to the screen as it is. Only the runner begins and ends a run; a failure of the program is the
    /// last event.
    fn pass(&mut self, event: Event, events: &mut Vec<Event>) {
        match &event.kind {
            EventKind::RunStarted { .. } | EventKind::RunFinished { .. } => {
                tracing::warn!(
                    event = event.type_name(),
                    "an executor cannot begin or end the run; its event is left out"
                );
            }
            EventKind::RunError { .. } => {
                if !self.has_failed {
                    self.close(events);
                    self.has_failed = true;
                    events.push(event);
                }
            }
            _ if self.has_failed => {}
            _ => events.push(event),
        }
    }
}

fn step(step_name: String, is_start: bool) -> Event {
    if is_start {
        EventKind::StepStarted { step_name }.into()
    } else {
        EventKind::StepFinished { step_name }.into()
    }
}

fn log(details: &ErrorDetails) {
    // Safe in a log: `message` and `traceback` have the text of the error only when the switch for private data is on.
    tracing::error!(
        executor = details.executor_id.as_deref(),
        error_type = details.error_type,
        traceback = details.traceback.as_deref(),
        "Workflow execution failed: {}",
        details.message
    );
}
