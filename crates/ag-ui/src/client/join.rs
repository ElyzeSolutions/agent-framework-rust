//! From the updates of the client to the whole answer.

use std::collections::HashMap;

use agent_framework_core::types::{
    Annotation, ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Content, MergeMode, Message,
    Result, Role,
};
use serde_json::Value;

use super::converter::{ANNOTATIONS, CUSTOM_EVENT};

/// Joins updates of an [`AgUiChatClient`](crate::AgUiChatClient) into the whole answer.
///
/// A server can send notes for a message, for example citations, when it writes the next one already. They go to the message that they
/// name. A plain join would make a second message with the same id of them.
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
    run_id: Option<String>,
    /// How many runs came before this one.
    run: usize,
    numbers: HashMap<(usize, String), usize>,
    /// The id of each number.
    ids: Vec<String>,
    notes: Vec<(usize, Vec<Annotation>)>,
}

impl AnswerJoiner {
    pub(super) fn push(&mut self, mut update: ChatResponseUpdate) -> Result<()> {
        self.follow_run(&update);
        let notes = notes_of(&mut update);
        let number = update.message_id.take().map(|id| self.number(id));
        if let (Some(number), Some(notes)) = (number, notes) {
            self.notes.push((number, notes));
            // What belongs to the whole answer stays. No message changes.
            update.contents.clear();
            update.role = None;
            update.author_name = None;
        } else {
            update.message_id = number.map(|number| number.to_string());
        }
        self.joiner.push(update)
    }

    /// The first id that comes names the run that is open, also when a text came before it.
    fn follow_run(&mut self, update: &ChatResponseUpdate) {
        let properties = update.additional_properties.as_ref();
        let id = properties.and_then(|properties| properties.get("run_id")?.as_str());
        if let Some(id) = id
            && self.run_id.as_deref() != Some(id)
        {
            if self.run_id.is_some() {
                self.run += 1;
            }
            self.run_id = Some(id.to_owned());
        }
    }

    fn number(&mut self, id: String) -> usize {
        let next = self.ids.len();
        let number = *self.numbers.entry((self.run, id.clone())).or_insert(next);
        if number == next {
            self.ids.push(id);
        }
        number
    }

    pub(super) fn finish(self) -> Result<ChatResponse> {
        let mut response = self.joiner.finish()?;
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
            message.message_id = id.cloned();
        }
        Ok(response)
    }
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
