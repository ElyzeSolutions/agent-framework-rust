//! A limit for the text of one result.

use agent_framework_core::types::{Content, ContentKind};

/// Cuts the texts after this many characters, over all contents together. A mark tells the model that something is missing, so it
/// does not take a part for the whole.
pub(crate) fn limit_text(contents: &mut Vec<Content>, limit: usize) {
    let mut left = limit;
    let mut missing = 0;
    for content in contents.iter_mut() {
        let ContentKind::Text(text) = &mut content.kind else {
            continue;
        };
        let count = text.text.chars().count();
        if count > left {
            let end = text.text.char_indices().nth(left).map_or(0, |(at, _)| at);
            text.text.truncate(end);
            missing += count - left;
            // A place in the text can be gone now.
            content.annotations = None;
        }
        left = left.saturating_sub(count);
    }
    if missing == 0 {
        return;
    }
    contents.retain(|content| content.as_text() != Some(""));
    contents.push(Content::text(format!(
        "[The result was too long. {missing} characters are missing. Ask for a smaller part.]"
    )));
}
