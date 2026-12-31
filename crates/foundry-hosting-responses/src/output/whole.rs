//! Whole messages as updates.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, MergeMode, Message,
};
use uuid::Uuid;

use super::usage::has_counts;

pub(crate) fn new_message_id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub(crate) fn update_of(message: Message) -> AgentResponseUpdate {
    let id = message.message_id.filter(|id| !id.is_empty());
    AgentResponseUpdate {
        role: Some(message.role),
        author_name: message.author_name,
        message_id: Some(id.unwrap_or_else(new_message_id)),
        ..AgentResponseUpdate::new(message.contents)
    }
}

/// The messages of an answer. Its total takes the place of the counts in the messages.
pub(crate) fn updates_of(response: AgentResponse) -> Vec<AgentResponseUpdate> {
    let total = response.usage_details.filter(has_counts);
    let mut replaces = false;
    let mut updates: Vec<_> = response.messages.into_iter().map(update_of).collect();
    if let Some(total) = total {
        for update in &mut updates {
            update.contents.retain(|content| {
                let ContentKind::Usage(usage) = &content.kind else {
                    return true;
                };
                replaces |= content.merge_mode == Some(MergeMode::Replace)
                    && has_counts(&usage.usage_details);
                false
            });
        }
        let total = Content::usage(total);
        let total = if replaces {
            total.with_merge_mode(MergeMode::Replace)
        } else {
            total
        };
        updates.push(AgentResponseUpdate::new(vec![total]));
    }
    if response.finish_reason.is_some() {
        if updates.is_empty() {
            updates.push(AgentResponseUpdate::default());
        }
        if let Some(last) = updates.last_mut() {
            last.finish_reason = response.finish_reason;
        }
    }
    updates
}
