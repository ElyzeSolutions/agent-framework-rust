//! The saved session of an answer, and what the host writes into it.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::Session;
use agent_framework_core::StateValue;
use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_foundry_hosting::{
    RequestScope, bind_hosted_user, close_approvals, session_key,
};
use serde_json::{Value, json};

use crate::failure::{Failure, Result};

/// The answer that works in a conversation of a service now.
pub(super) const CLAIM: &str = "_foundry_conversation_claim";
/// The last answer that a conversation accepted.
pub(super) const COMMITTED: &str = "_foundry_conversation_committed";
/// The conversation that a session belongs to.
pub(super) const CONVERSATION: &str = "_foundry_source_conversation";
/// The next answer of a session whose conversation is at a service.
pub(super) const CHILD: &str = "_foundry_service_child";
/// Work at the service of the model.
pub(super) const PROVIDER: &str = "_foundry_provider_background";

/// The sessions of one request.
#[derive(Clone)]
pub(super) struct Sessions {
    store: Arc<dyn SessionStore>,
    scope: Option<RequestScope>,
}

impl Sessions {
    pub(super) fn new(store: Arc<dyn SessionStore>, scope: Option<RequestScope>) -> Self {
        Self { store, scope }
    }

    pub(super) async fn load(&self, id: &str) -> Result<Option<Session>> {
        let key = session_key(self.scope.as_ref(), id)?;
        let session = self.store.load(&key).await?;
        if let Some(session) = &session {
            self.bind(session)?;
        }
        Ok(session)
    }

    /// A session for a new conversation.
    pub(super) fn fresh(&self) -> Result<Session> {
        let session = Session::new();
        self.bind(&session)?;
        Ok(session)
    }

    /// Writes the user into the session. A store of the program that mixes two users must not open the session of the other one.
    fn bind(&self, session: &Session) -> Result<()> {
        let user = self.scope.as_ref().and_then(RequestScope::user_id);
        let Some(user) = user.filter(|user| !user.trim().is_empty()) else {
            return Ok(());
        };
        bind_hosted_user(session, user).map_err(|error| match error.kind() {
            // A foreign session is one that is not there.
            ErrorKind::IntegrationInvalidAuth => {
                Failure::prompt("Cannot find an existing agent session.")
            }
            _ => Failure::internal(error),
        })
    }

    /// Saves the session. When another request saved it meanwhile, the conversation is busy.
    pub(super) async fn save(&self, id: &str, session: &Session) -> Result<()> {
        let key = session_key(self.scope.as_ref(), id)?;
        Ok(self.store.save(&key, session).await?)
    }
}

/// A copy that shares nothing with the session.
pub(super) fn copy(session: &Session) -> Result<Session> {
    let copy = serde_json::to_value(session).and_then(serde_json::from_value);
    copy.map_err(|error| Failure::internal(error.into()))
}

/// A copy with one more value. When the turn answers questions, nobody can answer them again in the copy.
pub(super) fn marked(
    session: &Session,
    is_answer: bool,
    mark: Option<(&str, &str)>,
) -> Result<Session> {
    let copy = if is_answer {
        close_approvals(session)?
    } else {
        copy(session)?
    };
    if let Some((key, id)) = mark {
        copy.set(key, id.to_owned());
    }
    Ok(copy)
}

pub(super) fn get<T: StateValue + Clone>(session: &Session, key: &str) -> Result<Option<T>> {
    Ok(session.get(key)?)
}

/// A value of the session. A `null` is the same as no value.
pub(super) fn value(session: &Session, key: &str) -> Result<Option<Value>> {
    Ok(get::<Value>(session, key)?.filter(|value| !value.is_null()))
}

/// True for a mark of any form. A damaged one must not open the conversation.
pub(super) fn has(session: &Session, key: &str) -> Result<bool> {
    Ok(value(session, key)?.is_some())
}

pub(super) fn refuse_busy(session: &Session) -> Result<()> {
    if has(session, CLAIM)? {
        return Err(Failure::prompt(
            "A service-backed conversation already has an in-flight turn. Wait for it to finish; if it failed or was cancelled after \
             dispatch, start a new conversation rather than reusing a possibly changed provider thread.",
        ));
    }
    Ok(())
}

/// The state of work at the service of the model.
#[derive(Debug, Clone, Default)]
pub(super) struct ProviderState {
    pub(super) answer: String,
    pub(super) token: JsonMap,
    pub(super) outputs: Vec<Value>,
    pub(super) is_complete: bool,
}

impl ProviderState {
    pub(super) fn save(&self, session: &Session) {
        let mut state = JsonMap::from_iter([
            ("outer_response_id".to_owned(), json!(self.answer)),
            ("continuation_token".to_owned(), json!(self.token)),
            ("outputs".to_owned(), json!(self.outputs)),
        ]);
        if self.is_complete {
            state.insert("completed".to_owned(), json!(true));
        }
        session.set(PROVIDER, state);
    }

    /// True when a session has work that is not complete.
    pub(super) fn is_open(state: Option<&Value>) -> bool {
        state.is_some_and(|state| !Self::has_ended(state))
    }

    pub(super) fn has_ended(state: &Value) -> bool {
        state.get("completed") == Some(&Value::Bool(true))
    }
}
