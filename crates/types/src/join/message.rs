//! Adds the message part of an update to the messages so far.

use std::collections::BTreeSet;

use crate::content::{Content, ContentKind, MergeMode};
use crate::{Message, Phase, Result, Role, UsageDetails};

use super::add::differ;
use super::calls::Calls;

/// What an update says about a message.
pub(super) struct MessagePart {
    pub(super) contents: Vec<Content>,
    pub(super) role: Option<Role>,
    pub(super) author_name: Option<String>,
    pub(super) message_id: Option<String>,
    pub(super) phase: Option<Phase>,
    pub(super) merge_mode: Option<MergeMode>,
}

/// The parts of an answer that a [`MessagePart`] changes.
pub(super) struct Target<'a> {
    pub(super) messages: &'a mut Vec<Message>,
    pub(super) usage: &'a mut Option<UsageDetails>,
    pub(super) unmeasured: &'a mut BTreeSet<String>,
    pub(super) calls: &'a mut Calls,
}

impl MessagePart {
    /// Adds this part to the last message, or starts a new one. An update without message data changes no message.
    pub(super) fn apply(self, target: &mut Target<'_>) -> Result<()> {
        let replaces = self.merge_mode == Some(MergeMode::Replace);
        let has_header = self.role.is_some()
            || self.author_name.is_some()
            || self.message_id.is_some()
            || self.phase.is_some();
        if self.contents.is_empty() && !has_header && !replaces {
            return Ok(());
        }
        if !target
            .messages
            .last()
            .is_some_and(|last| self.continues(last))
        {
            target
                .messages
                .push(Message::new(Role::ASSISTANT, Vec::new()));
            target.calls.clear();
        }
        let Some(message) = target.messages.last_mut() else {
            return Ok(());
        };
        if replaces {
            message.contents.clear();
            target.calls.clear();
        }
        if self.author_name.is_some() {
            message.author_name = self.author_name;
        }
        if let Some(role) = self.role {
            message.role = role;
        }
        if let Some(id) = self.message_id.filter(|id| !id.is_empty()) {
            message.message_id = Some(id);
        }
        if let Some(phase) = &self.phase {
            message.set_phase(phase);
        }
        for content in self.contents {
            match content.kind {
                ContentKind::FunctionCall(_) => {
                    target.calls.join(&mut message.contents, content)?;
                }
                ContentKind::Usage(usage) if content.merge_mode == Some(MergeMode::Replace) => {
                    *target.usage = Some(usage.usage_details);
                    target.unmeasured.clear();
                }
                ContentKind::Usage(usage) => {
                    let total = target.usage.get_or_insert_default();
                    total.add_tracked(&usage.usage_details, target.unmeasured);
                }
                _ => message.contents.push(content),
            }
        }
        Ok(())
    }

    /// Only a value that both have can start a new message. A value that is absent never does.
    fn continues(&self, last: &Message) -> bool {
        let role = self.role.as_ref().map(Role::as_str);
        !differ(self.message_id.as_deref(), last.message_id.as_deref())
            && !differ(self.author_name.as_deref(), last.author_name.as_deref())
            && role.is_none_or(|role| role.is_empty() || last.role == *role)
    }
}
