//! The state of one conversation.

mod finite;
pub mod keys;
mod state;

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::OwnerMark;
pub use finite::finite_json;
use state::State;
pub use state::StateValue;

/// The state of one conversation.
///
/// A copy is the same session. So a tool can keep a value, and the caller can read the state after an error. Each method holds a
/// short lock; no lock stays over an `await`.
///
/// The JSON form is the one of the Python version. Both can read what the other one saved, and values that this version does not
/// know stay as they are.
///
/// The id of a session is not a permission: the program checks who may open it.
#[derive(Clone)]
pub struct Session(Arc<Inner>);

struct Inner {
    id: String,
    data: Mutex<Data>,
    is_busy: AtomicBool,
    owner: OwnerMark,
}

#[derive(Default)]
struct Data {
    service_id: Option<Value>,
    state: State,
    notes: BTreeMap<String, Arc<dyn Any + Send + Sync>>,
}

/// The form in JSON.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename = "session")]
struct Saved {
    session_id: String,
    #[serde(default)]
    service_session_id: Option<Value>,
    #[serde(default)]
    state: JsonMap,
}

impl Session {
    /// An empty session with a new id.
    #[must_use]
    pub fn new() -> Self {
        Self::with_id("")
    }

    /// An empty session with an id of the program. An empty id becomes a new one.
    pub fn with_id(id: impl Into<String>) -> Self {
        Self::from_parts(id.into(), Data::default())
    }

    fn from_parts(mut id: String, data: Data) -> Self {
        if id.is_empty() {
            id = uuid::Uuid::new_v4().to_string();
        }
        Self(Arc::new(Inner {
            id,
            data: Mutex::new(data),
            is_busy: AtomicBool::new(false),
            owner: OwnerMark::new(),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Data> {
        self.0.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The id of the conversation in this program. The model service never gets it.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// What the model service needs to continue the conversation. Only the service can read it.
    #[must_use]
    pub fn service_id(&self) -> Option<Value> {
        self.lock().service_id.clone()
    }

    /// Changes what the model service needs to continue the conversation.
    pub fn set_service_id(&self, id: Option<Value>) {
        let mut data = self.lock();
        if data.service_id != id {
            data.service_id = id;
            data.state.touch();
        }
    }

    /// Looks at a value without a copy. The function must not use the session.
    ///
    /// # Errors
    ///
    /// The value does not have the form of `T`.
    pub fn read<T: StateValue, O>(
        &self,
        key: &str,
        look: impl FnOnce(Option<&T>) -> O,
    ) -> Result<O> {
        self.lock().state.read(key).map(look)
    }

    /// A copy of a value.
    ///
    /// # Errors
    ///
    /// The value does not have the form of `T`.
    pub fn get<T: StateValue + Clone>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.lock().state.read(key)?.cloned())
    }

    /// Sets a value.
    pub fn set<T: StateValue>(&self, key: &str, value: T) {
        self.lock().state.set(key, value);
    }

    /// Changes a value in one step. A missing value starts as the default of `T`. The function must not use the session.
    ///
    /// # Errors
    ///
    /// The value does not have the form of `T`. Then it stays as it is.
    pub fn update<T: StateValue + Default, O>(
        &self,
        key: &str,
        change: impl FnOnce(&mut T) -> O,
    ) -> Result<O> {
        self.lock().state.update(key, change)
    }

    /// Removes a value. The answer says whether it was there.
    #[expect(
        clippy::must_use_candidate,
        reason = "most callers only want the value to be gone"
    )]
    pub fn remove(&self, key: &str) -> bool {
        self.lock().state.remove(key)
    }

    /// Looks at a value and removes it in one step when the function says so. The answer says whether it was removed. The function must not
    /// use the session.
    ///
    /// # Errors
    ///
    /// The value does not have the form of `T`. Then it stays as it is.
    pub fn remove_if<T: StateValue>(
        &self,
        key: &str,
        is_wanted: impl FnOnce(&T) -> bool,
    ) -> Result<bool> {
        self.lock().state.remove_if(key, is_wanted)
    }

    /// True when the state has this key.
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.lock().state.contains(key)
    }

    /// The whole state as JSON.
    ///
    /// # Errors
    ///
    /// A value has no JSON form.
    pub fn state(&self) -> Result<JsonMap> {
        self.lock().state.to_json()
    }

    /// A number that grows with each change. A store that knows the number of its last save can skip a save.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.lock().state.revision()
    }

    /// To whom the session belongs, for a host that serves several people. It is not in the JSON form.
    #[must_use]
    pub fn owner(&self) -> &OwnerMark {
        &self.0.owner
    }

    /// What a store wrote about its copy of this session, for example the version that it loaded. `place` names the copy.
    #[must_use]
    pub fn store_note<T: Clone + 'static>(&self, place: &str) -> Option<T> {
        self.lock().notes.get(place)?.downcast_ref().cloned()
    }

    /// Keeps a note of a store. It belongs to this process: it is not in the JSON, and it is no change of the session.
    pub fn set_store_note<T: Send + Sync + 'static>(&self, place: &str, note: T) {
        self.lock().notes.insert(place.to_owned(), Arc::new(note));
    }

    /// Takes the session for one run. The session is free again when the lease is dropped.
    ///
    /// # Errors
    ///
    /// Another run uses the session. Two runs at the same time would mix their messages.
    pub fn begin_run(&self) -> Result<RunLease> {
        if self.0.is_busy.swap(true, Ordering::AcqRel) {
            let text = "The session has a run that did not end.";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
        Ok(RunLease(Arc::new(Held(self.clone()))))
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for Session {
    /// True for the same session, not for two sessions with the same values.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Session").field(&self.id()).finish()
    }
}

impl Serialize for Session {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let saved = Saved {
            session_id: self.id().to_owned(),
            service_session_id: self.service_id(),
            state: self.state().map_err(serde::ser::Error::custom)?,
        };
        saved.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Session {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let saved = Saved::deserialize(deserializer)?;
        let data = Data {
            service_id: saved.service_session_id,
            state: State::from_json(saved.state),
            ..Data::default()
        };
        Ok(Self::from_parts(saved.session_id, data))
    }
}

/// The right to run on a session. It ends when it is dropped, also when somebody drops a stream in the middle.
#[derive(Debug)]
#[must_use = "the run ends when this value is dropped, and another run can use the session"]
pub struct RunLease(Arc<Held>);

#[derive(Debug)]
struct Held(Session);

impl RunLease {
    /// The session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.0.0
    }

    /// A value for the run of an inner agent. An agent that wraps another one holds the session itself, and the inner agent works under the
    /// same right: see [`RunRequest::take_session`](crate::RunRequest::take_session).
    #[must_use]
    pub fn for_inner(&self) -> InnerLease {
        InnerLease(Arc::downgrade(&self.0))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.0.is_busy.store(false, Ordering::Release);
    }
}

/// The right of a run around this one. It holds nothing itself, so a value that somebody keeps too long does not keep the session busy.
#[derive(Debug, Clone)]
pub struct InnerLease(Weak<Held>);

impl InnerLease {
    /// The same right, while the outer run has it.
    pub(crate) fn of(&self, session: &Session) -> Option<RunLease> {
        let lease = RunLease(self.0.upgrade()?);
        (lease.session() == session).then_some(lease)
    }
}
