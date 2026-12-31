//! From the updates of the client to the whole answer.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{
    Annotation, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, ContentKind,
    MergeMode, Message, Result, Role,
};
use serde_json::Value;

use super::converter::{ANNOTATIONS, CUSTOM_EVENT};

/// What the end of a run says about it.
const OUTCOME: [&str; 4] = ["interrupt", "interrupts", "outcome", "result"];

/// Joins updates of an [`AgUiChatClient`](crate::AgUiChatClient) into the whole answer.
///
/// A server can send notes for a message, for example citations, when it writes the next one already. They go to the message that they
/// name. A plain join would make a second message with the same id of them.
///
/// With more than one run in the answer, each run has its own messages, and the questions, the result and the finish reason are those of
/// the last run.
///
/// # Errors
///
/// Two parts of one function call do not join.
pub fn join_updates(updates: impl IntoIterator<Item = ChatResponseUpdate>) -> Result<ChatResponse> {
    let mut joiner = AnswerJoiner::default();
    updates
        .into_iter()
        .try_for_each(|update| joiner.push(update))?;
    joiner.finish()
}

/// Joins one update after the other.
///
/// Two runs in one answer can use the same id for different messages. So inside, a message has a number for its run and its id.
#[derive(Default)]
pub(super) struct AnswerJoiner {
    joiner: ChatResponseJoiner,
    /// How many runs came before this one.
    run: usize,
    /// What is known of the run that is open.
    now: Run,
    numbers: HashMap<(usize, String), usize>,
    /// The id of each number. A message can come without one.
    ids: Vec<Option<String>>,
    notes: Vec<(usize, Vec<Annotation>)>,
}

#[derive(Default)]
struct Run {
    id: Option<String>,
    is_ended: bool,
    has_reason: bool,
    outcome: BTreeSet<&'static str>,
    has_message: bool,
    /// The first message of this run, while it has no id. The next id is for it.
    nameless: Option<usize>,
}

impl AnswerJoiner {
    pub(super) fn push(&mut self, mut update: ChatResponseUpdate) -> Result<()> {
        self.follow_run(&update);
        let notes = notes_of(&mut update);
        if update
            .role
            .as_ref()
            .is_some_and(|role| *role != Role::ASSISTANT)
        {
            self.now.nameless = None;
        }
        let number = match update.message_id.take() {
            Some(id) => Some(self.number(id)),
            None if update.contents.is_empty() => None,
            None => self.nameless(),
        };
        if let (Some(number), Some(notes)) = (number, notes) {
            self.notes.push((number, notes));
            // What belongs to the whole answer stays. No message changes.
            update.contents.clear();
            update.role = None;
            update.author_name = None;
        } else {
            self.now.has_message |= number.is_some();
            update.message_id = number.map(|number| number.to_string());
        }
        self.joiner.push(update)
    }

    /// The first id that comes names the run that is open, also when a text came before it.
    ///
    /// After the end of a run, a start is always another run, also without an id or with the same one.
    fn follow_run(&mut self, update: &ChatResponseUpdate) {
        self.now.has_reason |= update.finish_reason.is_some();
        let Some(properties) = &update.additional_properties else {
            return;
        };
        if let Some(id) = properties.get("run_id") {
            let id = id.as_str();
            let is_other = id.is_some() && self.now.id.is_some() && self.now.id.as_deref() != id;
            if is_other || (self.now.is_ended && is_start(update)) {
                self.run += 1;
                self.now = Run {
                    has_reason: update.finish_reason.is_some(),
                    ..Run::default()
                };
            }
            if let Some(id) = id {
                self.now.id = Some(id.to_owned());
            }
            let is_error = |content: &Content| matches!(content.kind, ContentKind::Error(_));
            self.now.is_ended |=
                update.finish_reason.is_some() || update.contents.iter().any(is_error);
        }
        let said = OUTCOME.into_iter();
        let said = said.filter(|name| properties.contains_key(*name));
        self.now.outcome.extend(said);
    }

    fn number(&mut self, id: String) -> usize {
        let key = (self.run, id);
        if let Some(number) = self.numbers.get(&key) {
            return *number;
        }
        let id = Some(key.1.clone());
        let nameless = self.now.nameless.take();
        let number = if let Some(number) = nameless
            && let Some(place) = self.ids.get_mut(number)
        {
            *place = id;
            number
        } else {
            self.add(id)
        };
        self.numbers.insert(key, number);
        number
    }

    /// Something without an id goes to the last message. But the first one of a later run must not go to a message of the run before.
    fn nameless(&mut self) -> Option<usize> {
        if self.run == 0 || self.now.has_message {
            return None;
        }
        let number = self.add(None);
        self.now.nameless = Some(number);
        Some(number)
    }

    fn add(&mut self, id: Option<String>) -> usize {
        self.ids.push(id);
        self.ids.len() - 1
    }

    pub(super) fn finish(self) -> Result<ChatResponse> {
        let mut response = self.joiner.finish()?;
        // A question of an earlier run is not open any more.
        for name in OUTCOME {
            if !self.now.outcome.contains(name) {
                response.additional_properties.remove(name);
            }
        }
        if !self.now.has_reason {
            response.finish_reason = None;
        }
        let mut places = HashMap::new();
        for (place, message) in response.messages.iter().enumerate() {
            if let Some(number) = message.message_id.as_deref().and_then(|id| id.parse().ok()) {
                places.entry(number).or_insert(place);
            }
        }
        for (number, notes) in self.notes {
            if notes.is_empty() {
                continue;
            }
            let place = places.entry(number).or_insert(response.messages.len());
            if let Some(message) = response.messages.get_mut(*place) {
                add_notes(message, notes);
            } else {
                let mut message = Message::new(Role::ASSISTANT, Vec::new());
                message.message_id = Some(number.to_string());
                add_notes(&mut message, notes);
                response.messages.push(message);
            }
        }
        for message in &mut response.messages {
            let number = message.message_id.as_deref().and_then(|id| id.parse().ok());
            let id = number.and_then(|number: usize| self.ids.get(number));
            message.message_id = id.cloned().flatten();
        }
        Ok(response)
    }
}

/// An update of `RUN_STARTED` has nothing but the ids of its run.
fn is_start(update: &ChatResponseUpdate) -> bool {
    let properties = update.additional_properties.as_ref();
    update.contents.is_empty()
        && update.finish_reason.is_none()
        && update.message_id.is_none()
        && properties.is_none_or(|properties| !properties.contains_key(CUSTOM_EVENT))
}

fn add_notes(message: &mut Message, notes: Vec<Annotation>) {
    let is_text = |content: &&mut Content| content.as_text().is_some();
    if let Some(text) = message.contents.iter_mut().find(is_text) {
        text.annotations.get_or_insert_default().extend(notes);
    } else {
        let mut text = Content::text("");
        text.annotations = Some(notes);
        message.contents.push(text);
    }
}

/// The notes of an update that has nothing but notes for its message.
///
/// A middleware can make updates of the whole answer again. They keep the last custom event, but they are messages.
fn notes_of(update: &mut ChatResponseUpdate) -> Option<Vec<Annotation>> {
    let event = update.additional_properties.as_ref()?.get(CUSTOM_EVENT)?;
    let id = update.message_id.as_deref().filter(|id| !id.is_empty())?;
    let names_it = event.get("value").and_then(|value| value.get("messageId"));
    let is_ours = event.get("name").is_some_and(|name| name == ANNOTATIONS)
        && names_it.and_then(Value::as_str) == Some(id)
        && update.merge_mode != Some(MergeMode::Replace);
    let is_empty = |content: &Content| {
        content.as_text() == Some("")
            && content.additional_properties.is_empty()
            && content.merge_mode != Some(MergeMode::Replace)
    };
    if !is_ours || !update.contents.iter().all(is_empty) {
        return None;
    }
    let contents = update.contents.iter_mut();
    let notes = contents.filter_map(|content| content.annotations.take());
    Some(notes.flatten().collect())
}
