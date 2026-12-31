//! Many updates become one answer.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Result, UsageDetails,
};

/// Joins contents as the answer of a model does it: neighboring texts become one, and token counts go to the total.
pub(super) fn joined(
    contents: impl Iterator<Item = Vec<Content>>,
) -> Result<(Vec<Content>, Option<UsageDetails>)> {
    let updates: Vec<_> = contents.map(ChatResponseUpdate::new).collect();
    let response = ChatResponse::from_updates(updates)?;
    let messages = response.messages.into_iter();
    let contents = messages.flat_map(|message| message.contents).collect();
    Ok((contents, response.usage_details))
}

/// All texts, one after the other.
pub(super) fn text_of(contents: &[Content]) -> String {
    contents.iter().filter_map(Content::as_text).collect()
}

/// The contents of one update for a whole answer: the token counts come last.
pub(super) fn with_usage(contents: &[Content], usage: Option<&UsageDetails>) -> Vec<Content> {
    let usage = usage.cloned().map(Content::usage);
    contents.iter().cloned().chain(usage).collect()
}
