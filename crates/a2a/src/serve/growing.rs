//! The message that grows now, for an agent that replaces a part of it.

use std::mem::take;

use a2a::Part;
use agent_framework_core::types::{
    AgentResponseJoiner, AgentResponseUpdate, Content, ContentKind, ErrorContent, JsonMap,
    MergeMode, Raw, Result,
};

use super::events::answer_parts;

/// All parts of one artifact.
///
/// The rules for a replacement are the ones of a whole answer: a text takes the place of the texts next to it, and an update can take
/// the place of the whole message. What the message had before the agent went on with another one always stays.
#[derive(Debug, Default)]
pub(super) struct Growing {
    answer: AgentResponseJoiner,
    /// How often the agent came back to the message.
    turn: u32,
}

/// What an artifact has now.
pub(super) struct Shown {
    pub parts: Vec<Part>,
    pub properties: JsonMap,
}

fn is_visible(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::Text(_) | ContentKind::Data(_) | ContentKind::Uri(_)
    )
}

/// Only what counts for the parts. A tool call has no part, but the texts before and after it are two texts.
fn kept(content: &Content) -> Option<Content> {
    if content.as_usage().is_some() {
        return None;
    }
    if !is_visible(content) {
        return Some(ErrorContent::default().into());
    }
    let mut kept = content.clone();
    // What the provider gave is not for others, and it can be bigger than the text.
    kept.raw = Raw::default();
    Some(kept)
}

impl Growing {
    /// The agent goes on with this message after another one.
    pub(super) fn go_on(&mut self) {
        self.turn = self.turn.saturating_add(1);
    }

    /// Adds an update. True when it takes back something, so its parts alone do not say what the message is now.
    pub(super) fn add(&mut self, update: &AgentResponseUpdate) -> Result<bool> {
        let is_whole = |mode: Option<MergeMode>| mode == Some(MergeMode::Replace);
        let mut contents = update.contents.iter();
        let replaces = is_whole(update.merge_mode)
            || contents.any(|content| content.as_text().is_some() && is_whole(content.merge_mode));
        self.answer.push(AgentResponseUpdate {
            contents: update.contents.iter().filter_map(kept).collect(),
            role: update.role.clone(),
            author_name: update.author_name.clone(),
            message_id: Some(self.turn.to_string()),
            merge_mode: update.merge_mode,
            additional_properties: update.additional_properties.clone(),
            ..AgentResponseUpdate::default()
        })?;
        Ok(replaces)
    }

    /// The whole message as it is now.
    pub(super) fn shown(&mut self) -> Result<Shown> {
        let answer = take(&mut self.answer).finish()?;
        let contents = answer.messages.iter().flat_map(|one| &one.contents);
        let parts = answer_parts(contents.filter(|one| is_visible(one)))?;
        let properties = answer.additional_properties.clone();
        self.answer = answer.into();
        Ok(Shown { parts, properties })
    }
}
