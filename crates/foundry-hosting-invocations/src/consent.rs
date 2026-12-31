//! An error that a person can remove with a consent.

use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind};
use agent_framework_foundry::toolbox::ConsentNeeded;

/// The consents that an error asks for. `None`: the error is about something else.
pub(crate) fn wanted(error: &Error) -> Option<Vec<Content>> {
    if let Some(needed) = ConsentNeeded::of(error) {
        return Some(needed.contents());
    }
    if error.kind() != ErrorKind::UserInputRequired {
        return None;
    }
    let contents = error.detail::<Vec<Content>>()?;
    let is_consent = |content: &Content| matches!(content.kind, ContentKind::ConsentRequest(_));
    let is_only_consent = !contents.is_empty() && contents.iter().all(is_consent);
    is_only_consent.then(|| contents.clone())
}
