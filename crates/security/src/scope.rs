//! What a session keeps: the label of the conversation, the hidden contents, and the log of the violations.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{Label, VariableStore, combine};

/// The key of the state without a [`SecureAgent`](crate::SecureAgent). It is the one of the Python version.
pub(crate) const STANDALONE_KEY: &str = "__agent_framework_fides_security__";

const SCOPE_ID: &str = "scope_id";
pub(crate) const CONTEXT_LABEL: &str = "context_label";
const AUDIT_LOG: &str = "audit_log";

/// The states of the runs without a session. Each run has its own one, and it is gone after the run.
#[derive(Default)]
pub(crate) struct RunScopes(Mutex<Vec<(Weak<str>, Scope)>>);

impl RunScopes {
    /// The state of a run. All calls of a run share one id, and the run holds it until its end.
    pub(crate) fn of(&self, run_id: &Arc<str>) -> Scope {
        let mut scopes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        scopes.retain(|(id, _)| id.strong_count() > 0);
        let is_run = |id: &Weak<str>| id.upgrade().is_some_and(|id| id == *run_id);
        if let Some((_, scope)) = scopes.iter().find(|(id, _)| is_run(id)) {
            return scope.clone();
        }
        let scope = Scope::standalone();
        scopes.push((Arc::downgrade(run_id), scope.clone()));
        scope
    }
}

/// The security state of one session. A copy is the same state.
///
/// A value that cannot be read is always an error. An empty state in its place would forget that the conversation is untrusted.
#[derive(Clone, PartialEq)]
pub struct Scope {
    session: Session,
    key: Arc<str>,
}

impl fmt::Debug for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scope")
            .field("session", &self.session)
            .field("key", &self.key)
            .finish()
    }
}

impl Scope {
    /// The state below a key of a session.
    pub fn new(session: &Session, key: impl Into<Arc<str>>) -> Self {
        Self {
            session: session.clone(),
            key: key.into(),
        }
    }

    /// A state that no session has. It ends with its last copy.
    #[must_use]
    pub fn standalone() -> Self {
        let id = format!("local:{}", uuid::Uuid::new_v4().simple());
        Self::new(&Session::with_id(id), STANDALONE_KEY)
    }

    /// The owner of the hidden contents: the id of the session.
    #[must_use]
    pub fn id(&self) -> &str {
        self.session.id()
    }

    /// The label of the conversation. A new one is trusted and public.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn context_label(&self) -> Result<Label> {
        self.look(label_of)
    }

    /// Sets the label of the conversation. Only the program may do this, because the new label can be looser.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn set_context_label(&self, label: &Label) -> Result<()> {
        self.change(|state| put_label(state, label))
    }

    /// Joins a label into the one of the conversation, in one step. The answer is the new label.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn restrict(&self, label: &Label) -> Result<Label> {
        let (old, new) = self.change(|state| {
            let old = label_of(state)?;
            let new = combine([&old, label]);
            put_label(state, &new)?;
            Ok((old, new))
        })?;
        if (old.integrity, old.confidentiality) != (new.integrity, new.confidentiality) {
            // Safe in a log: `integrity` and `confidentiality` are words of this crate.
            tracing::info!(
                integrity = new.integrity.as_str(),
                confidentiality = new.confidentiality.as_str(),
                "The label of the conversation is stricter now."
            );
        }
        Ok(new)
    }

    /// The hidden contents.
    #[must_use]
    pub fn variables(&self) -> VariableStore {
        VariableStore::of(self.clone())
    }

    /// The violations, the oldest first.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn audit_log(&self) -> Result<Vec<JsonMap>> {
        self.look(|state| {
            let entries = list(state, AUDIT_LOG)?.into_iter().flatten();
            entries.map(|entry| decode(entry, AUDIT_LOG)).collect()
        })
    }

    /// Adds a violation to the log.
    pub(crate) fn add_to_audit_log(&self, entry: &JsonMap) -> Result<()> {
        let entry = encode(entry)?;
        self.change(|state| {
            let entries = state
                .entry(AUDIT_LOG)
                .or_insert_with(|| Value::Array(Vec::new()));
            let entries = entries.as_array_mut().ok_or_else(|| damaged(AUDIT_LOG))?;
            entries.push(entry);
            Ok(())
        })
    }

    /// True when the state is below this key.
    pub(crate) fn has_key(&self, key: &str) -> bool {
        &*self.key == key
    }

    /// Empties the log.
    ///
    /// # Errors
    ///
    /// The state cannot be read.
    pub fn clear_audit_log(&self) -> Result<()> {
        self.change(|state| {
            state.remove(AUDIT_LOG);
            Ok(())
        })
    }

    /// Looks at the state. A missing state is an empty one.
    pub(crate) fn look<T>(&self, look: impl FnOnce(&JsonMap) -> Result<T>) -> Result<T> {
        self.session.read(&self.key, |state: Option<&JsonMap>| {
            let empty = JsonMap::new();
            let state = state.unwrap_or(&empty);
            self.check_owner(state)?;
            look(state)
        })?
    }

    /// Changes the state in one step. After an error the state is as it was, when `change` checks before it writes.
    pub(crate) fn change<T>(&self, change: impl FnOnce(&mut JsonMap) -> Result<T>) -> Result<T> {
        self.session.update(&self.key, |state: &mut JsonMap| {
            self.check_owner(state)?;
            state.insert(SCOPE_ID.to_owned(), Value::from(self.id()));
            change(state)
        })?
    }

    fn check_owner(&self, state: &JsonMap) -> Result<()> {
        match state.get(SCOPE_ID) {
            None => Ok(()),
            Some(Value::String(id)) if id == self.id() => Ok(()),
            Some(Value::String(id)) if !id.is_empty() => Err(Error::new(
                ErrorKind::Storage,
                "The security state belongs to a different security scope.",
            )),
            Some(_) => Err(damaged(SCOPE_ID)),
        }
    }
}

pub(crate) fn label_of(state: &JsonMap) -> Result<Label> {
    let label = state.get(CONTEXT_LABEL);
    label.map_or_else(|| Ok(Label::default()), read_label)
}

pub(crate) fn put_label(state: &mut JsonMap, label: &Label) -> Result<()> {
    state.insert(CONTEXT_LABEL.to_owned(), encode(label)?);
    Ok(())
}

/// Reads a stored label. It must be complete.
pub(crate) fn read_label(value: &Value) -> Result<Label> {
    decode(value, "label").map_err(|error| {
        let text = "A stored label must contain a valid integrity and confidentiality.";
        Error::new(ErrorKind::Storage, text).with_source(error)
    })
}

/// A section of the state that is an object.
pub(crate) fn section<'a>(state: &'a JsonMap, name: &str) -> Result<Option<&'a JsonMap>> {
    let section = state.get(name).filter(|section| !section.is_null());
    let read = |section: &'a Value| section.as_object().ok_or_else(|| damaged(name));
    section.map(read).transpose()
}

/// A section of the state that is an object, to change it.
pub(crate) fn section_mut<'a>(state: &'a mut JsonMap, name: &str) -> Result<&'a mut JsonMap> {
    let section = state.entry(name).or_insert(Value::Null);
    if section.is_null() {
        *section = Value::Object(JsonMap::new());
    }
    section.as_object_mut().ok_or_else(|| damaged(name))
}

fn list<'a>(state: &'a JsonMap, name: &str) -> Result<Option<&'a Vec<Value>>> {
    let section = state.get(name).filter(|section| !section.is_null());
    let read = |section: &'a Value| section.as_array().ok_or_else(|| damaged(name));
    section.map(read).transpose()
}

/// Writes a value as a JSON text. So nobody who loads the session takes a content of a stranger for a type of the framework.
pub(crate) fn encode<T: Serialize>(value: &T) -> Result<Value> {
    let text = serde_json::to_string(value);
    let text = text.map_err(|error| {
        let text = "A value of the security state has no JSON form.";
        Error::new(ErrorKind::Storage, text).with_source(error)
    })?;
    Ok(Value::String(text))
}

/// Reads a JSON text of [`encode`].
pub(crate) fn decode<T: DeserializeOwned>(value: &Value, name: &str) -> Result<T> {
    let text = value.as_str().ok_or_else(|| damaged(name))?;
    // The error of the parser can show a part of the content.
    serde_json::from_str(text).map_err(|_| damaged(name))
}

pub(crate) fn damaged(name: &str) -> Error {
    let text = format!("The security state has an invalid value for {name:?}.");
    Error::new(ErrorKind::Storage, text)
}
