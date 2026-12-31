//! What a session of a hosted agent starts with, and for whom it works.

use std::fmt;

use agent_framework_core::types::{Error, Result};
use agent_framework_core::{ChatContext, Session};
use agent_framework_transport::ExtraHeaders;
use http::{HeaderName, HeaderValue};
use serde_json::Value;

use super::{HOSTED_SESSION_KEY, USER_IDENTITY_KEY};
use crate::project::wrong;

const HEADER: HeaderName = HeaderName::from_static("x-ms-user-identity");

/// Binds a session to a machine of a hosted agent, to a conversation, or to a user.
///
/// ```
/// use agent_framework_foundry::agent::HostedSession;
/// # fn example() -> Result<(), agent_framework_core::types::Error> {
/// let binding = HostedSession {
///     user_identity: Some("alice".to_owned()),
///     ..HostedSession::default()
/// };
/// let session = binding.start()?;
/// # Ok(())
/// # }
/// # example().unwrap();
/// ```
#[derive(Clone, Default)]
pub struct HostedSession {
    /// The handle of a machine that exists already. Without it, the service starts one, and the session keeps its handle.
    pub handle: Option<String>,
    /// The conversation or the response to continue.
    pub conversation_id: Option<String>,
    /// The user for whom the program asks. The service gets it with each request of the session, in the header `x-ms-user-identity`,
    /// and it separates the data of its users by it. So take it from the login of your program, and never from a text of the user.
    pub user_identity: Option<String>,
}

impl HostedSession {
    /// Makes a new session with these values.
    ///
    /// # Errors
    ///
    /// A value is empty, or the user has a letter that a header cannot have.
    pub fn start(self) -> Result<Session> {
        let session = Session::new();
        self.bind(&session)?;
        Ok(session)
    }

    /// Writes these values into a session. A value that is absent changes nothing.
    ///
    /// # Errors
    ///
    /// A value is empty, the user has a letter that a header cannot have, or the session works for another user already: its machine and
    /// its conversation belong to that one, so start a new session. Then the session is as before.
    pub fn bind(self, session: &Session) -> Result<()> {
        let is_empty = |it: &Option<String>| it.as_deref().is_some_and(|it| it.trim().is_empty());
        if [&self.handle, &self.conversation_id, &self.user_identity]
            .into_iter()
            .any(is_empty)
        {
            return Err(wrong("A value of a hosted session must not be empty."));
        }
        if let Some(user) = self.user_identity {
            header(&user)?;
            let user = Value::from(user);
            // One step, so that of two users at the same time only one gets the session.
            let is_free = session.update(USER_IDENTITY_KEY, |known: &mut Value| {
                if known.is_null() {
                    *known = user.clone();
                }
                *known == user
            })?;
            if !is_free {
                return Err(wrong(
                    "The session works for another user already. Start a new session for this one.",
                ));
            }
        }
        if let Some(handle) = self.handle {
            session.set(HOSTED_SESSION_KEY, Value::from(handle));
        }
        if let Some(id) = self.conversation_id {
            session.set_service_id(Some(id.into()));
        }
        Ok(())
    }
}

/// The handle leads to files of a user, and the identity is a name. So only the presence is shown.
impl fmt::Debug for HostedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedSession")
            .field("has_handle", &self.handle.is_some())
            .field("has_conversation", &self.conversation_id.is_some())
            .field("has_user_identity", &self.user_identity.is_some())
            .finish()
    }
}

/// Puts the user of the session into the headers of this model call. It wins over a header of the program with the same name.
///
/// A saved session can hold anything, so the value is checked here too. A bad one stops the call: without the header, the service would
/// work for another user.
pub(super) fn write(context: &mut ChatContext) -> Result<()> {
    let Some(session) = &context.session else {
        return Ok(());
    };
    let value = match session.get::<Value>(USER_IDENTITY_KEY)? {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::String(user)) if !user.trim().is_empty() => header(&user)?,
        Some(_) => return Err(unusable()),
    };
    let values = &mut context.request.call.values;
    let mut headers = values.get::<ExtraHeaders>().cloned().unwrap_or_default();
    headers.0.insert(HEADER, value);
    values.typed_mut().insert(headers);
    Ok(())
}

fn header(user: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_bytes(user.as_bytes()).map_err(|_| unusable())?;
    value.set_sensitive(true);
    Ok(value)
}

/// The text does not repeat the value.
fn unusable() -> Error {
    wrong("The user identity of the session is empty or has a letter that a header cannot have.")
}
