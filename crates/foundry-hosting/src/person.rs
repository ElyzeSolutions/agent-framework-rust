//! For which user of the service a session is.

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::config::wrong;

/// The place in the session. Its start keeps it away from agents below the one that runs, and from the state that a screen can change.
const USER: &str = "_foundry_hosted_user_id";

/// The user of the service that this session belongs to. There is none for a session of your own machine.
///
/// This is the user of the saved session. [`RequestContext::user_id`](crate::RequestContext::user_id) is the one who asks now.
#[must_use]
pub fn hosted_user_id(session: &Session) -> Option<String> {
    session.get(USER).ok().flatten()
}

/// Gives a session to a user, or checks that it is the one of this user already.
///
/// A host calls it for each loaded session, before the run. The stores of this crate keep the sessions of two users apart. This is the
/// second lock for a store of the program that mixes them.
///
/// # Errors
///
/// The session belongs to another user, or the id is blank. The session does not change then, and the error has no id.
pub fn bind_hosted_user(session: &Session, user_id: &str) -> Result<()> {
    if user_id.trim().is_empty() {
        return Err(wrong("The id of the hosted user must not be blank."));
    }
    let is_other = |known: &Option<String>| known.as_deref().is_some_and(|known| known != user_id);
    let has_other = session.update(USER, |known: &mut Option<String>| {
        if is_other(known) {
            return true;
        }
        *known = Some(user_id.to_owned());
        false
    })?;
    if has_other {
        let text = "This session belongs to another hosted user.";
        return Err(Error::new(ErrorKind::IntegrationInvalidAuth, text));
    }
    Ok(())
}
