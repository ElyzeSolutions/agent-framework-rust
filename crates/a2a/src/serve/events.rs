//! Turns the answer of an agent into events of a task.

use std::collections::HashMap;

use a2a::{
    Artifact, Message as WireMessage, Part, Role as WireRole, StreamResponse,
    TaskArtifactUpdateEvent, TaskState, TaskStatus, TaskStatusUpdateEvent,
};
use agent_framework_core::types::{
    AgentResponseUpdate, Content, ContentKind, JsonMap, Message, Result, Role,
};
use uuid::Uuid;

use super::growing::Growing;
use crate::convert::{parts_from_contents, to_wire};

/// One piece of an answer.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum AnswerItem<'a> {
    /// A whole message. An agent that does not stream gives these.
    Message(&'a Message),
    /// A part of an answer that grows.
    Update(&'a AgentResponseUpdate),
}

/// The task that gets the events.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskPlace {
    /// The id of the task.
    pub task_id: String,
    /// The id of the conversation.
    pub context_id: String,
}

impl TaskPlace {
    /// The place of a task.
    #[must_use]
    pub fn new(task_id: impl Into<String>, context_id: impl Into<String>) -> Self {
        Self {
            task_id: task_id.into(),
            context_id: context_id.into(),
        }
    }

    /// A new state of the task.
    #[must_use]
    pub fn status(&self, state: TaskState, message: Option<WireMessage>) -> StreamResponse {
        StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: self.task_id.clone(),
            context_id: self.context_id.clone(),
            status: TaskStatus {
                state,
                message,
                timestamp: None,
            },
            metadata: None,
        })
    }

    /// A message of the agent, for [`status`](Self::status).
    #[must_use]
    pub fn message(&self, parts: Vec<Part>, metadata: &JsonMap) -> WireMessage {
        WireMessage {
            task_id: Some(self.task_id.clone()),
            context_id: Some(self.context_id.clone()),
            metadata: to_wire(metadata),
            ..WireMessage::new(WireRole::Agent, parts)
        }
    }

    /// A result, or a part of one. With `append` the parts go behind the ones that the artifact has.
    #[must_use]
    pub fn artifact(&self, artifact: Artifact, append: bool, is_last: bool) -> StreamResponse {
        StreamResponse::ArtifactUpdate(TaskArtifactUpdateEvent {
            task_id: self.task_id.clone(),
            context_id: self.context_id.clone(),
            artifact,
            append: append.then_some(true),
            last_chunk: is_last.then_some(true),
            metadata: None,
        })
    }
}

/// Decides what others see of the answer of an agent. There is one for each run.
///
/// ```
/// use agent_framework_a2a::protocol::{Part, StreamResponse, TaskState};
/// use agent_framework_a2a::{AnswerItem, ArtifactWriter, EventWriter, TaskPlace};
/// use agent_framework_core::types::Result;
///
/// /// Says at once that a message came, then gives it as usual.
/// struct Loud(ArtifactWriter);
///
/// impl EventWriter for Loud {
///     fn write(&mut self, item: AnswerItem<'_>, place: &TaskPlace) -> Result<Vec<StreamResponse>> {
///         let news = place.message(vec![Part::text("News!")], &Default::default());
///         let mut events = vec![place.status(TaskState::Working, Some(news))];
///         events.extend(self.0.write(item, place)?);
///         Ok(events)
///     }
/// }
/// ```
pub trait EventWriter: Send {
    /// The events for one piece.
    ///
    /// # Errors
    ///
    /// The piece cannot be sent. Then the task fails.
    fn write(&mut self, item: AnswerItem<'_>, place: &TaskPlace) -> Result<Vec<StreamResponse>>;

    /// The events after the last piece, also when the run failed.
    ///
    /// # Errors
    ///
    /// Something cannot be sent. Then the task fails.
    fn finish(&mut self, place: &TaskPlace) -> Result<Vec<StreamResponse>> {
        let _ = place;
        Ok(Vec::new())
    }
}

/// The ready [`EventWriter`]: each message of the agent becomes one artifact with the id of the message.
///
/// Texts and files go out. Tool calls, thoughts and the like stay inside, and so do messages of a person.
///
/// When the agent replaces a text that it gave before, the artifact goes out again as a whole, without `append`.
#[derive(Debug, Default)]
pub struct ArtifactWriter {
    marks_last: bool,
    /// The artifacts that others know, with the messages that the agent can come back to. A complete artifact has none.
    known: HashMap<String, Option<Growing>>,
    /// The message that grows now, and its artifact.
    current: Option<Current>,
    /// The newest part, when the last one gets a mark.
    held: Option<Piece>,
}

#[derive(Debug)]
struct Current {
    /// Nothing until the agent names it.
    message_id: Option<String>,
    artifact_id: String,
    growing: Growing,
}

/// A part of an artifact, or the whole one again.
#[derive(Debug)]
struct Piece {
    artifact: Artifact,
    is_whole: bool,
}

fn artifact(id: &str, parts: Vec<Part>, properties: Option<&JsonMap>) -> Artifact {
    Artifact {
        artifact_id: id.to_owned(),
        name: None,
        description: None,
        parts,
        metadata: properties.and_then(to_wire),
        extensions: None,
    }
}

impl ArtifactWriter {
    /// A writer that sends each part at once.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the last part of each artifact with `lastChunk`. Nobody knows which part is the last one before the next one comes. So
    /// each part waits for the one behind it, for example during a tool call.
    #[must_use]
    pub fn with_last_marks(mut self) -> Self {
        self.marks_last = true;
        self
    }

    /// The message of this id. A part without an id belongs to the message before it.
    fn turn_to(&mut self, message_id: Option<&str>, place: &TaskPlace) -> Vec<StreamResponse> {
        let message_id = message_id.filter(|id| !id.is_empty()).map(str::to_owned);
        if let Some(current) = &mut self.current {
            let known = &mut current.message_id;
            if known.is_none() || message_id.is_none() || *known == message_id {
                *known = known.take().or(message_id);
                return Vec::new();
            }
        }
        let events = self.leave(place);
        let artifact_id = message_id.clone().unwrap_or_else(new_id);
        let (artifact_id, growing) = match self.known.get_mut(&artifact_id).map(Option::take) {
            None => (artifact_id, Growing::default()),
            Some(Some(mut growing)) => {
                growing.go_on();
                (artifact_id, growing)
            }
            // The artifact is complete, so the same message goes on in a new one.
            Some(None) => (new_id(), Growing::default()),
        };
        self.current = Some(Current {
            message_id,
            artifact_id,
            growing,
        });
        events
    }

    /// Ends the message of now. The agent can come back to it, except when its last part has a mark.
    fn leave(&mut self, place: &TaskPlace) -> Vec<StreamResponse> {
        let events = self.close(place);
        if let Some(current) = self.current.take()
            && !self.marks_last
            && let Some(known) = self.known.get_mut(&current.artifact_id)
        {
            *known = Some(current.growing);
        }
        events
    }

    fn close(&mut self, place: &TaskPlace) -> Vec<StreamResponse> {
        let held = self.held.take().into_iter();
        held.map(|piece| self.send(piece, true, place)).collect()
    }

    fn send(&mut self, piece: Piece, is_last: bool, place: &TaskPlace) -> StreamResponse {
        let Piece { artifact, is_whole } = piece;
        let before = self.known.insert(artifact.artifact_id.clone(), None);
        place.artifact(artifact, before.is_some() && !is_whole, is_last)
    }

    fn update(
        &mut self,
        update: &AgentResponseUpdate,
        place: &TaskPlace,
    ) -> Result<Vec<StreamResponse>> {
        let mut events = self.turn_to(update.message_id.as_deref(), place);
        let Some(current) = &mut self.current else {
            return Ok(events);
        };
        let id = &current.artifact_id;
        let is_whole = current.growing.add(update)?;
        let artifact = if is_whole {
            // The new text has the one that waits.
            self.held = None;
            let mut shown = current.growing.shown()?;
            if shown.parts.is_empty() && self.known.contains_key(id) {
                // An artifact has at least one part.
                shown.parts.push(Part::text(""));
            }
            artifact(id, shown.parts, Some(&shown.properties))
        } else {
            let parts = answer_parts(&update.contents)?;
            artifact(id, parts, update.additional_properties.as_ref())
        };
        if artifact.parts.is_empty() {
            return Ok(events);
        }
        let piece = Piece { artifact, is_whole };
        if self.marks_last {
            let before = self.held.replace(piece);
            events.extend(before.map(|before| self.send(before, false, place)));
        } else {
            events.push(self.send(piece, false, place));
        }
        Ok(events)
    }

    fn message(&mut self, message: &Message, place: &TaskPlace) -> Result<Vec<StreamResponse>> {
        let mut events = self.leave(place);
        let parts = answer_parts(&message.contents)?;
        if parts.is_empty() {
            return Ok(events);
        }
        let own = message.message_id.clone().filter(|id| !id.is_empty());
        // A whole message never goes behind another one.
        let own = own.filter(|id| !self.known.contains_key(id));
        let id = own.unwrap_or_else(new_id);
        let piece = Piece {
            artifact: artifact(&id, parts, Some(&message.additional_properties)),
            is_whole: true,
        };
        events.push(self.send(piece, true, place));
        Ok(events)
    }
}

impl EventWriter for ArtifactWriter {
    fn write(&mut self, item: AnswerItem<'_>, place: &TaskPlace) -> Result<Vec<StreamResponse>> {
        match item {
            AnswerItem::Update(update) if update.role == Some(Role::USER) => Ok(Vec::new()),
            AnswerItem::Message(message) if message.role == Role::USER => Ok(Vec::new()),
            AnswerItem::Update(update) => self.update(update, place),
            AnswerItem::Message(message) => self.message(message, place),
        }
    }

    fn finish(&mut self, place: &TaskPlace) -> Result<Vec<StreamResponse>> {
        Ok(self.close(place))
    }
}

/// The parts of an answer that others may see.
pub(super) fn answer_parts<'a>(
    contents: impl IntoIterator<Item = &'a Content>,
) -> Result<Vec<Part>> {
    let is_answer = |content: &&Content| {
        let is_answer = match &content.kind {
            ContentKind::Text(body) => !body.text.is_empty(),
            ContentKind::Data(file) | ContentKind::Uri(file) => !file.uri.is_empty(),
            _ => false,
        };
        if !is_answer {
            let kind = content.type_name();
            tracing::debug!("Skipping unsupported content type for A2A: {kind}");
        }
        is_answer
    };
    let mut parts = parts_from_contents(contents.into_iter().filter(is_answer))?;
    // The properties of a content are for this program, for example the ids of the model service.
    for part in &mut parts {
        part.metadata = None;
    }
    Ok(parts)
}

pub(super) fn new_id() -> String {
    Uuid::new_v4().to_string()
}
