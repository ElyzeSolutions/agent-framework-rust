//! An answer as JSON, or as events.

use agent_framework_core::AgentStream;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Error, ErrorKind, JsonMap, Result,
};
use agent_framework_hosting::HostError;
use futures_util::{Stream, StreamExt as _, stream};
use serde_json::{Value, json};

use super::ResponseEvent;
#[cfg(feature = "workflows")]
use super::output::StepRule;
use super::output::{MediaRule, Writer};
use super::payload::{self, ResponseHead};

/// The model when nobody names one.
const NO_MODEL: &str = "agent";

/// How an answer ends: the name of the last event, and the answer.
pub(super) type Ending = (&'static str, JsonMap);

/// What the first events tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Begin {
    Created,
    Running,
    Queued,
}

/// Turns the answer of an agent into the JSON of an answer of the API.
///
/// # Errors
///
/// The answer has something that the API has no form for, for example a picture that stands alone, or counts below zero.
pub fn responses_from_run(result: &AgentResponse, head: &ResponseHead) -> Result<JsonMap> {
    from_run(result, head, MediaRule::Refuse)
}

pub(super) fn from_run(
    result: &AgentResponse,
    head: &ResponseHead,
    media: MediaRule,
) -> Result<JsonMap> {
    let status = payload::status(result)?;
    let mut writer = Writer::new(media);
    writer.events.quiet = true;
    add_messages(&mut writer, result, status)?;
    let model = payload::model(result).unwrap_or(NO_MODEL);
    let mut payload = head.payload(status, model, writer.items().to_vec());
    payload::end(&mut payload, result, status, false)?;
    Ok(payload)
}

fn add_messages(writer: &mut Writer, result: &AgentResponse, status: &str) -> Result<()> {
    let messages = result.messages.iter();
    let messages = messages.map(|message| {
        (
            message.message_id.as_deref(),
            &message.role,
            message.contents.as_slice(),
        )
    });
    writer.add_whole(messages, status)
}

/// Turns the pieces of an answer into events, one step after the other. It does no waiting, so any server can use it.
///
/// Call [`start`](Self::start) once, [`update`](Self::update) for each piece, and [`finish`](Self::finish) at the end, also when the
/// run failed. [`responses_from_streaming_run`] does all of it for a stream.
pub struct ResponseEvents {
    head: ResponseHead,
    writer: Writer,
    model: Option<String>,
    usual_model: String,
    begin: Begin,
    telemetry: Telemetry,
    answer: JsonMap,
}

impl std::fmt::Debug for ResponseEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseEvents")
            .field("id", &self.head.id)
            .finish_non_exhaustive()
    }
}

impl ResponseEvents {
    /// The events of this answer.
    #[must_use]
    pub fn new(head: ResponseHead) -> Self {
        Self {
            head,
            writer: Writer::new(MediaRule::Refuse),
            model: None,
            usual_model: NO_MODEL.to_owned(),
            begin: Begin::Created,
            telemetry: Telemetry::process().clone(),
            answer: JsonMap::new(),
        }
    }

    /// Says what happens with a picture or a file that stands alone.
    #[must_use]
    pub fn with_media(mut self, rule: MediaRule) -> Self {
        self.writer.media = rule;
        self
    }

    /// Says whether the answer has items for the steps of a workflow. The run must have the value
    /// [`ShowSteps`](agent_framework_workflows::ShowSteps), otherwise the workflow tells nothing about them.
    #[cfg(feature = "workflows")]
    #[must_use]
    pub fn with_steps(mut self, rule: StepRule) -> Self {
        self.writer.steps.rule = rule;
        self
    }

    /// Writes also the fields that some clients need when there is nothing to say: a count that the agent does not know is 0, and
    /// each text has an empty list of probabilities.
    #[must_use]
    pub fn full(mut self) -> Self {
        self.writer.full = true;
        self
    }

    /// Adds the event `response.in_progress` after the first one, as the service does.
    #[must_use]
    pub fn with_progress(mut self) -> Self {
        self.begin = Begin::Running;
        self
    }

    /// The answer waits first (`response.queued`) and then runs.
    #[must_use]
    pub fn with_queue(mut self) -> Self {
        self.begin = Begin::Queued;
        self
    }

    /// The model of the answer until the agent names one.
    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.usual_model = model.into();
        self
    }

    /// Makes no events, only the answer at the end.
    #[must_use]
    pub fn quiet(mut self) -> Self {
        self.writer.events.quiet = true;
        self
    }

    /// Says whether the log may have the reason of a failure. Without it the switches of the process count.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// The first events.
    pub fn start(&mut self) -> Vec<ResponseEvent> {
        let steps: &[(&str, &str)] = match self.begin {
            Begin::Created => &[("response.created", "in_progress")],
            Begin::Running => &[
                ("response.created", "in_progress"),
                ("response.in_progress", "in_progress"),
            ],
            Begin::Queued => &[
                ("response.created", "queued"),
                ("response.queued", "queued"),
                ("response.in_progress", "in_progress"),
            ],
        };
        for (name, status) in steps {
            self.answer = self.head.payload(status, self.model(), Vec::new());
            let answer = &self.answer;
            let events = &mut self.writer.events;
            events.push(name, || [("response", Value::Object(answer.clone()))]);
        }
        self.writer.events.take()
    }

    fn model(&self) -> &str {
        self.model.as_deref().unwrap_or(&self.usual_model)
    }

    /// The events of one piece.
    ///
    /// # Errors
    ///
    /// The API has no form for the piece. Stop the run then and give the error to [`finish`](Self::finish). Events that came before
    /// the mistake are in the ones of `finish`.
    pub fn update(&mut self, update: &AgentResponseUpdate) -> Result<Vec<ResponseEvent>> {
        if self.model.is_none() {
            self.model = update.model.clone().filter(|model| !model.is_empty());
        }
        self.writer.add_piece(update)?;
        Ok(self.writer.events.take())
    }

    /// The last events. The very last one tells how the answer ended.
    ///
    /// The reader never learns why a run failed, only that a step of a workflow failed when it sees the steps. The log has the id of the answer and the kind of the error, and the reason only when
    /// sensitive data is on.
    pub fn finish(&mut self, end: Result<&AgentResponse>) -> Vec<ResponseEvent> {
        let done = end.and_then(|result| self.conclude(result));
        self.finish_with(done)
    }

    /// The last events of an answer that somebody stopped.
    pub fn cancel(&mut self) -> Vec<ResponseEvent> {
        self.writer.end("incomplete");
        let output = self.writer.items().to_vec();
        let answer = self.head.payload("cancelled", self.model(), output);
        self.finish_with(Ok(("response.cancelled", answer)))
    }

    pub(super) fn finish_with(&mut self, end: Result<Ending>) -> Vec<ResponseEvent> {
        let (name, answer) = end.unwrap_or_else(|error| {
            self.log(&error);
            let told = error.downcast_ref::<HostError>();
            ("response.failed", self.failed(told))
        });
        self.answer.clone_from(&answer);
        let events = &mut self.writer.events;
        events.push(name, || [("response", Value::Object(answer))]);
        events.take()
    }

    /// Ends all items and makes the finished answer, without telling it.
    pub(super) fn conclude(&mut self, result: &AgentResponse) -> Result<Ending> {
        let status = payload::status(result)?;
        let name = match status {
            "completed" => "response.completed",
            "incomplete" => "response.incomplete",
            "failed" => "response.failed",
            _ => {
                let text = format!(
                    "Response stream finalized with unsupported status '{status}'; expected `completed`, `incomplete`, or `failed`"
                );
                return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
            }
        };
        // Some agents give no pieces, only the whole answer.
        if self.writer.is_empty() {
            add_messages(&mut self.writer, result, status)?;
        }
        if self.model.is_none() {
            self.model = payload::model(result).map(str::to_owned);
        }
        let mut last = JsonMap::new();
        payload::end(&mut last, result, status, self.writer.full)?;
        self.writer.end(status);
        let output = self.writer.items().to_vec();
        let mut answer = self.head.payload(status, self.model(), output);
        answer.extend(last);
        Ok((name, answer))
    }

    fn failed(&mut self, told: Option<&HostError>) -> JsonMap {
        self.writer.end("incomplete");
        let output = self.writer.items().to_vec();
        let mut answer = self.head.payload("failed", self.model(), output);
        answer
            .entry("metadata")
            .or_insert_with(|| Value::Object(JsonMap::new()));
        let reason = self.writer.reason.as_deref();
        let reason = reason.or(told.map(|error| &*error.message));
        let reason = reason.unwrap_or(HostError::INTERNAL);
        let error = json!({"code": "server_error", "message": reason});
        answer.insert("error".to_owned(), error);
        answer
    }

    /// The answer as it was in the last event that has one.
    #[must_use]
    pub fn answer(&self) -> &JsonMap {
        &self.answer
    }

    fn log(&self, error: &Error) {
        let (id, kind) = (&self.head.id, error.kind());
        let text = format!(
            "Responses stream failed (phase=stream processing, response_id={id}, error_type={kind:?})."
        );
        if self.telemetry.is_sensitive() {
            // Safe in a log: `text` has only the id of the answer and the kind of the error.
            tracing::error!(error = %self.telemetry.log_text(error), "{text}");
        } else {
            // Safe in a log: `text` has only the id of the answer and the kind of the error.
            tracing::error!("{text}");
        }
    }
}

/// Turns a streamed run into events. The last one is `response.completed`, `response.incomplete` or `response.failed`.
///
/// The run stops when the events are dropped, and it waits while nobody reads them.
pub fn responses_from_streaming_run(
    run: AgentStream,
    head: ResponseHead,
) -> impl Stream<Item = ResponseEvent> + Send {
    ResponseEvents::new(head).read(run)
}

impl ResponseEvents {
    /// The same as [`responses_from_streaming_run`], with these settings.
    pub fn read(self, run: AgentStream) -> impl Stream<Item = ResponseEvent> + Send {
        let steps = stream::unfold(
            (self, Some(run), true),
            async |(mut events, run, is_first)| {
                let mut run = run?;
                if is_first {
                    let first = events.start();
                    return Some((first, (events, Some(run), false)));
                }
                let last = match run.next().await {
                    Some(Ok(update)) => match events.update(&update) {
                        Ok(next) => return Some((next, (events, Some(run), false))),
                        Err(error) => events.finish(Err(error)),
                    },
                    Some(Err(error)) => events.finish(Err(error)),
                    None => match run.finish().await {
                        Ok(result) => events.finish(Ok(&result)),
                        Err(error) => events.finish(Err(error)),
                    },
                };
                Some((last, (events, None, false)))
            },
        );
        steps.flat_map(stream::iter)
    }
}
