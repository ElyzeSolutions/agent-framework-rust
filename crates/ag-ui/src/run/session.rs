//! The session of the agent for one run.
//!
//! The server makes a new session for each request. What must live longer comes from the snapshot store and from the store of
//! approvals, never from the client.

use std::collections::BTreeSet;

use agent_framework_core::telemetry::{log_private, log_text};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Agent, Session, keys};
use serde_json::Value;

use super::{AgUiOptions, ConversationKeeper};
use crate::snapshots::ThreadSnapshot;

/// The key of the snapshot with the id of the conversation at the model service.
const SERVICE_ID: &str = "__ag_ui_provider_service_session_id";
/// Handles of a model service that nobody may write, also when a wrapper hides the agent that knows them.
const SERVICE_HANDLES: &[&str] = &[keys::HOSTED_SESSION, keys::HOSTED_USER];
/// The fields of a record of approvals. The program chooses the key of the record, so it is known by its form too.
const AUTHORITY: &[&str] = &[
    "rules",
    "queued_approval_requests",
    "collected_approval_responses",
    "pending_approval_requests",
    "already_approved_approval_request_groups",
    "pending_mixed_pause_batch",
];

/// The session, and which of its keys belong to the client.
pub(super) struct RunSession {
    pub(super) session: Session,
    /// The keys that the client sent.
    shared: BTreeSet<String>,
    /// The keys that never go to the snapshot.
    left_out: BTreeSet<String>,
    has_service: bool,
}

impl RunSession {
    /// Makes the session: first what the server knows, then the state of the client. The client can replace an open value of the
    /// last run, but no protected one.
    pub(super) async fn open(
        agent: &dyn Agent,
        options: &AgUiOptions,
        id: String,
        given_thread: Option<&str>,
        stored: Option<&ThreadSnapshot>,
        state: &JsonMap,
    ) -> Result<Self> {
        let has_service = options.conversation != ConversationKeeper::Client;
        let session = Session::with_id(id);
        let mut known = stored
            .and_then(|it| it.session_state.clone())
            .unwrap_or_default();
        let known_id = known.remove(SERVICE_ID).filter(|id| !id.is_null());
        match options.conversation {
            ConversationKeeper::Client => {}
            ConversationKeeper::ServiceThread => {
                session.set_service_id(given_thread.map(Value::from));
            }
            ConversationKeeper::Service if options.snapshots.is_none() => {
                let text = "A conversation at the model service requires snapshot persistence, or the id of the thread as its id.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            ConversationKeeper::Service => {
                if known_id.is_none()
                    && let Some(start) = &options.start_conversation
                {
                    start(session.clone()).await?;
                }
            }
        }
        if has_service && known_id.is_some() {
            session.set_service_id(known_id);
        }
        let handles = service_handles(agent);
        for (key, value) in known {
            if has_service || !handles.contains(&key) {
                session.set(&key, value);
            }
        }
        let mut left_out = BTreeSet::from([keys::APPROVALS.to_owned(), keys::HISTORY.to_owned()]);
        left_out.extend(agent.history_keys());
        if !has_service {
            left_out.extend(handles.iter().cloned());
        }
        let mut protected = protected_keys(agent, options, handles);
        // The program can write records too, when it starts the conversation.
        let known = session.state()?;
        let records = known.into_iter().filter(|(_, value)| is_record(value));
        protected.extend(records.map(|(key, _)| key));
        let shared = share(&session, state, &protected);
        Ok(Self {
            session,
            shared,
            left_out,
            has_service,
        })
    }

    /// What the next run of the thread needs, for the private part of the snapshot. The state of the client is not in it, because
    /// it has its own place, and the approvals neither.
    pub(super) fn continuation(&self) -> Option<JsonMap> {
        let mut state = match self.session.state() {
            Ok(state) => state,
            Err(error) => {
                tracing::error!(error = %log_text(&error), "the state of a session has no JSON form; the snapshot is saved without it");
                return None;
            }
        };
        state.retain(|key, _| !self.shared.contains(key) && !self.left_out.contains(key));
        if self.has_service
            && let Some(id) = self.session.service_id()
        {
            state.insert(SERVICE_ID.to_owned(), id);
        }
        (!state.is_empty()).then_some(state)
    }
}

fn service_handles(agent: &dyn Agent) -> BTreeSet<String> {
    let reserved = SERVICE_HANDLES.iter().map(|&key| key.to_owned());
    reserved.chain(agent.session_keys()).collect()
}

/// The keys that the client may not write. The names of the framework itself are not in it, see [`keys::is_of_program`].
fn protected_keys(
    agent: &dyn Agent,
    options: &AgUiOptions,
    handles: BTreeSet<String>,
) -> BTreeSet<String> {
    let mut protected = handles;
    protected.extend(agent.approval_keys());
    protected.extend(agent.provider_keys());
    protected.extend(agent.history_keys());
    protected.extend(options.protected_keys.iter().cloned());
    protected
}

/// Writes the state of the client to the session, and gives the keys that it wrote.
fn share(session: &Session, state: &JsonMap, protected: &BTreeSet<String>) -> BTreeSet<String> {
    let mut shared = BTreeSet::new();
    let mut refused = Vec::new();
    for (key, value) in state {
        if protected.contains(key) || !keys::is_of_program(key) {
            continue;
        }
        if carries_authority(value) {
            refused.push(key);
        } else {
            session.set(key, value.clone());
            shared.insert(key.clone());
        }
    }
    warn_refused(refused);
    shared
}

/// Does this value of the server hold approvals, also when there are none now?
fn is_record(value: &Value) -> bool {
    AUTHORITY.iter().any(|name| value.get(*name).is_some())
}

/// Would this value give an approval that the server does not know?
fn carries_authority(value: &Value) -> bool {
    let Value::Object(fields) = value else {
        return false;
    };
    AUTHORITY.iter().any(|name| match fields.get(*name) {
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        _ => false,
    })
}

fn warn_refused(mut names: Vec<&String>) {
    if names.is_empty() {
        return;
    }
    names.sort();
    let more = match names.len().saturating_sub(5) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let short = |name: &&String| format!("'{}'", name.chars().take(120).collect::<String>());
    let shown: Vec<_> = names.iter().take(5).map(short).collect();
    // Safe in a log: `more` is a number.
    tracing::warn!(
        "Ignoring client Shared State {}{more}: it carries tool approval authority, which is server-owned.",
        log_private(&shown.join(", "))
    );
}
