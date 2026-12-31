//! One run of the agent.

use std::borrow::Cow;

use a2a::{
    A2AError, Message as WireMessage, Part, SendMessageConfiguration, StreamResponse, Task,
    TaskState, TaskStatus,
};
use a2a_server::ExecutorContext;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    AgentResponse, Error, ErrorKind, JsonMap, Message, Result, Role,
};
use agent_framework_core::{AgentStream, Delivery, RunRequest, StopToken};
use futures_util::StreamExt as _;
use tokio::sync::mpsc;

use super::events::{AnswerItem, EventWriter, TaskPlace, answer_parts};
use super::executor::{Settings, place_of};
use super::handler::Hints;
use super::request::A2ARequest;
use super::sessions::Opened;
use crate::convert::{contents_from_parts, joined, message_properties, role_of};

/// What a caller gets when the server keeps the reason for itself.
const FAILED: &str =
    "The agent encountered an unexpected error and could not complete the request.";

/// A message to work on.
pub(super) struct Order {
    pub place: TaskPlace,
    pub message: WireMessage,
    /// The server has no task for the message yet.
    pub is_new: bool,
    pub streamed: Option<bool>,
    pub configuration: Option<SendMessageConfiguration>,
    pub metadata: Option<std::collections::HashMap<String, serde_json::Value>>,
    pub caller: Option<String>,
}

impl Order {
    pub(super) fn read(context: ExecutorContext, caller: Option<String>) -> Result<Self, A2AError> {
        let place = place_of(context.task_id, context.context_id)?;
        let Some(message) = context.message else {
            let text = "Message must be provided in the RequestContext";
            return Err(A2AError::invalid_params(text));
        };
        let hints = Hints::read(&context.service_params);
        Ok(Self {
            place,
            message,
            is_new: context.stored_task.is_none(),
            streamed: hints.streamed,
            configuration: hints.configuration,
            metadata: context.metadata,
            caller,
        })
    }

    /// The request of the run.
    fn request(&self, settings: &Settings, task_id: Option<String>) -> Result<RunRequest> {
        let mut values = settings.accepted.values(self.metadata.as_ref());
        values.extend(settings.values.clone());
        let request = A2ARequest {
            caller: self.caller.clone(),
            context_id: self.place.context_id.clone(),
            task_id,
            metadata: joined([&self.metadata]),
            configuration: self.configuration.clone(),
        };
        Ok(RunRequest {
            options: settings.options.clone(),
            values: values.with(request),
            ..RunRequest::new(read_message(&self.message)?)
        })
    }
}

/// The message of a caller. A caller speaks as a person, whatever role it gives itself.
fn read_message(message: &WireMessage) -> Result<Message> {
    let contents = contents_from_parts(&message.parts, None).map_err(|error| {
        let text = format!("The message cannot be read: {}", error.message());
        Error::new(ErrorKind::AgentInvalidRequest, text).with_source(error)
    })?;
    let mut read = Message::new(role_of(&a2a::Role::User), contents);
    read.message_id = Some(message.message_id.clone()).filter(|id| !id.is_empty());
    read.additional_properties = message_properties(&message.metadata);
    Ok(read)
}

type Out = mpsc::Sender<StreamResponse>;

/// Sends events. It does not matter when nobody reads them any more: the stop token says so to the agent.
async fn send(out: &Out, events: impl IntoIterator<Item = StreamResponse>) {
    for event in events {
        let _ = out.send(event).await;
    }
}

/// Does the whole work of a task, from the first event to the last.
pub(super) async fn work(settings: &Settings, order: Order, stop: StopToken, out: &Out) {
    let place = &order.place;
    if order.is_new {
        let task = StreamResponse::Task(new_task(&order));
        send(out, [task]).await;
    }
    let states = [TaskState::Submitted, TaskState::Working];
    send(out, states.map(|state| place.status(state, None))).await;
    let end = match run_task(settings, &order, &stop, out).await {
        Ok(end) => end,
        Err(error) if error.kind() == ErrorKind::Cancelled => {
            place.status(TaskState::Canceled, None)
        }
        Err(error) => {
            log(&error);
            let message = failure_message(place, settings.tells_errors.then_some(&error));
            place.status(TaskState::Failed, Some(message))
        }
    };
    send(out, [end]).await;
}

/// Runs the agent and gives the last event.
async fn run_task(
    settings: &Settings,
    order: &Order,
    stop: &StopToken,
    out: &Out,
) -> Result<StreamResponse> {
    let place = &order.place;
    let is_streamed = settings.stream.or(order.streamed).unwrap_or(false);
    let mut request = order.request(settings, Some(place.task_id.clone()))?;
    if !is_streamed {
        request.delivery = Delivery::Whole;
    }
    let mut writer = (settings.writer)();
    let mut is_sent = false;
    let answer = in_session(settings, order, request, stop, async |mut stream| {
        if is_streamed {
            is_sent = pass_on(&mut stream, &mut *writer, place, out).await?;
        }
        let answer = stream.finish().await;
        // An agent can give its answer only at the end, also to a reader of a stream.
        if let (false, Ok(answer)) = (is_sent, &answer)
            && answer.continuation_token.is_none()
        {
            for message in with_properties(answer) {
                send(out, writer.write(AnswerItem::Message(&message), place)?).await;
            }
        }
        // Also after a failure: a part can still wait for its mark.
        let rest = writer.finish(place)?;
        send(out, rest).await;
        answer
    })
    .await?;
    if answer.continuation_token.is_none() {
        return Ok(place.status(TaskState::Completed, None));
    }
    // The work goes on somewhere else, so this is not the end of the task.
    let parts = if is_sent {
        Vec::new()
    } else {
        parts_of(&answer)?
    };
    let message = place.message(parts, &answer.additional_properties);
    let message = Some(message).filter(|message| !message.parts.is_empty());
    Ok(place.status(TaskState::Working, message))
}

/// The messages of an answer. The last one also has the properties of the whole answer, because a task has no other place for them. Its
/// own properties win.
fn with_properties(answer: &AgentResponse) -> impl Iterator<Item = Cow<'_, Message>> {
    let of_answer = &answer.additional_properties;
    let messages = &answer.messages;
    let last = messages
        .iter()
        .rposition(|message| message.role != Role::USER)
        .filter(|_| !of_answer.is_empty());
    messages.iter().enumerate().map(move |(at, message)| {
        if Some(at) != last {
            return Cow::Borrowed(message);
        }
        let mut message = message.clone();
        let own = std::mem::replace(&mut message.additional_properties, of_answer.clone());
        message.additional_properties.extend(own);
        Cow::Owned(message)
    })
}

/// Sends each update. True when one had a part of the answer.
async fn pass_on(
    stream: &mut AgentStream,
    writer: &mut dyn EventWriter,
    place: &TaskPlace,
    out: &Out,
) -> Result<bool> {
    let mut is_sent = false;
    while let Some(update) = stream.next().await {
        // The end of the stream gives the error again, after the parts that wait went out.
        let Ok(update) = update else { break };
        send(out, writer.write(AnswerItem::Update(&update), place)?).await;
        is_sent |= update.has_answer();
    }
    Ok(is_sent)
}

/// Runs the agent in the session of the conversation, and saves the session after it.
async fn in_session(
    settings: &Settings,
    order: &Order,
    mut request: RunRequest,
    stop: &StopToken,
    read: impl AsyncFnOnce(AgentStream) -> Result<AgentResponse>,
) -> Result<AgentResponse> {
    let agent = &settings.agent;
    let info = agent.info();
    // The id of an agent can be new in each process.
    let name = info.name.as_deref().unwrap_or(&info.id);
    let caller = order.caller.as_deref();
    let open = settings
        .sessions
        .open(name, caller, &order.place.context_id);
    let opened: Opened = tokio::select! {
        opened = open => opened?,
        reason = stop.stopped() => {
            return Err(Error::new(ErrorKind::Cancelled, reason.as_str()));
        }
    };
    request.session = Some(opened.session.clone());
    request.stop = stop.clone();
    // The run ends with its stream, before the session is saved.
    let answer = read(agent.respond(request)).await;
    match (answer, opened.save().await) {
        (Ok(answer), saved) => saved.map(|()| answer),
        (Err(error), saved) => {
            if let Err(second) = saved {
                tracing::warn!(error = %log_text(&second), "the session of a failed run was not saved");
            }
            Err(error)
        }
    }
}

/// Runs the agent for an answer without a task.
pub(super) async fn answer(
    settings: &Settings,
    order: Order,
    stop: StopToken,
) -> Result<WireMessage, A2AError> {
    let run = async {
        let mut request = order.request(settings, None)?;
        request.delivery = Delivery::Whole;
        let whole = async |stream: AgentStream| stream.finish().await;
        let answer = in_session(settings, &order, request, &stop, whole).await?;
        let parts = parts_of(&answer)?;
        let mut message = order.place.message(parts, &answer.additional_properties);
        message.task_id = None;
        let id = answer.response_id.filter(|id| !id.is_empty());
        message.message_id = id.unwrap_or(message.message_id);
        Ok(message)
    };
    run.await.map_err(|error: Error| {
        log(&error);
        A2AError::internal(failure_text(settings.tells_errors.then_some(&error)))
    })
}

/// What a person may see of a whole answer.
fn parts_of(answer: &AgentResponse) -> Result<Vec<Part>> {
    let messages = answer.messages.iter();
    let messages = messages.filter(|message| message.role != Role::USER);
    answer_parts(messages.flat_map(|message| &message.contents))
}

fn new_task(order: &Order) -> Task {
    Task {
        id: order.place.task_id.clone(),
        context_id: order.place.context_id.clone(),
        status: TaskStatus {
            state: TaskState::Submitted,
            message: None,
            timestamp: None,
        },
        artifacts: None,
        history: Some(vec![order.message.clone()]),
        metadata: None,
    }
}

fn log(error: &Error) {
    tracing::error!(error = %log_text(error), "A2AExecutor encountered an error during execution.");
}

fn failure_text(told: Option<&Error>) -> &str {
    told.map_or(FAILED, Error::message)
}

pub(super) fn failure_message(place: &TaskPlace, told: Option<&Error>) -> WireMessage {
    place.message(vec![Part::text(failure_text(told))], &JsonMap::new())
}
