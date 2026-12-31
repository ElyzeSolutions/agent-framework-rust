//! The mode in the state of a session.

use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::state::type_name;

/// The key of the mode in the state of the provider.
const CURRENT: &str = "current_mode";
/// The key of the mode before a change of the program. It waits here until the model gets the notice.
const PREVIOUS: &str = "previous_mode_for_notification";

/// Whether the model gets a message about a change of the mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The next run starts with a message about the change. A model that chose its mode in an earlier answer else goes on as before.
    NextRun,
    /// No message, for a tool that the model called itself. A notice that waits goes away too.
    None,
}

/// The modes that a session can have, and which one it has.
///
/// ```
/// use agent_framework_core::Session;
/// use agent_framework_harness::mode::{Modes, Notice};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let session = Session::new();
/// let modes = Modes::default();
/// assert_eq!(modes.current(&session)?, "plan");
/// modes.change(&session, "execute", Notice::NextRun)?;
/// assert_eq!(modes.current(&session)?, "execute");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Modes {
    source_id: Arc<str>,
    /// The stored name and the name for people, in the order of the program.
    names: Arc<[(String, String)]>,
    start: String,
}

impl Default for Modes {
    /// `plan` and `execute`.
    fn default() -> Self {
        let name = |name: &str| (name.to_owned(), name.to_owned());
        Self {
            source_id: super::ModeProvider::ID.into(),
            names: [name("plan"), name("execute")].into(),
            start: "plan".to_owned(),
        }
    }
}

impl Modes {
    /// Modes with these names. A new session starts with the first one. Large and small letters are the same.
    ///
    /// # Errors
    ///
    /// There is no name, or a name comes twice.
    pub fn new<N: AsRef<str>>(names: impl IntoIterator<Item = N>) -> Result<Self> {
        let mut known: Vec<(String, String)> = Vec::new();
        for name in names {
            let shown = name.as_ref().trim();
            let stored = shown.to_lowercase();
            if known.iter().any(|(name, _)| *name == stored) {
                let text = format!("Duplicate mode configured: {}.", name.as_ref());
                return Err(invalid(text));
            }
            known.push((stored, shown.to_owned()));
        }
        let first = known.first();
        let first =
            first.ok_or_else(|| invalid("available_modes must contain at least one mode."))?;
        Ok(Self {
            source_id: super::ModeProvider::ID.into(),
            start: first.0.clone(),
            names: known.into(),
        })
    }

    /// Sets the mode of a new session.
    ///
    /// # Errors
    ///
    /// There is no such mode.
    pub fn with_default(mut self, mode: &str) -> Result<Self> {
        self.start = self.find(mode)?;
        Ok(self)
    }

    /// Sets the id of the provider. The mode is kept under it.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.source_id = id.into();
        self
    }

    /// The id under which the mode is kept.
    pub(super) fn id(&self) -> &str {
        &self.source_id
    }

    /// The mode of a new session.
    #[must_use]
    pub fn default_mode(&self) -> &str {
        &self.start
    }

    /// The names of the modes as they are stored: with small letters.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(stored, _)| &**stored)
    }

    /// The name of a mode for people. A mode that is not known any more keeps its stored name.
    pub(super) fn shown<'a>(&'a self, mode: &'a str) -> &'a str {
        let known = self.names.iter().find(|(stored, _)| stored == mode);
        known.map_or(mode, |(_, shown)| shown)
    }

    fn find(&self, mode: &str) -> Result<String> {
        let stored = mode.trim().to_lowercase();
        if self.names().any(|name| name == stored) {
            return Ok(stored);
        }
        let names = self.names.iter().map(|(_, shown)| format!("'{shown}'"));
        let names = names.collect::<Vec<_>>().join(", ");
        Err(invalid(format!(
            "Invalid mode: {mode}. Supported modes are {names}."
        )))
    }

    /// The mode in the state, when it is one of these modes.
    fn stored(&self, state: Option<&Value>) -> Result<Option<String>> {
        match state {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(state)) => {
                let mode = state.get(CURRENT).and_then(Value::as_str);
                Ok(mode.and_then(|mode| self.find(mode).ok()))
            }
            Some(other) => Err(self.damaged(other)),
        }
    }

    /// The mode of a session. A session without a mode, or with one that is not known any more, gets the default.
    ///
    /// # Errors
    ///
    /// The state has a wrong form. It stays as it is.
    pub fn current(&self, session: &Session) -> Result<String> {
        let stored = session.read(&self.source_id, |state| self.stored(state))??;
        match stored {
            Some(mode) => Ok(mode),
            None => self.update(session, |_| ()).map(|(mode, ())| mode),
        }
    }

    /// Changes the mode of a session. The answer is the stored name.
    ///
    /// # Errors
    ///
    /// There is no such mode, or the state has a wrong form. The state stays as it is.
    pub fn change(&self, session: &Session, mode: &str, notice: Notice) -> Result<String> {
        let mode = self.find(mode)?;
        self.with_state(session, |state| {
            let before = state.insert(CURRENT.to_owned(), mode.clone().into());
            match (notice, before) {
                (Notice::None, _) => {
                    state.remove(PREVIOUS);
                }
                (Notice::NextRun, Some(Value::String(before))) if before != mode => {
                    state.insert(PREVIOUS.to_owned(), before.into());
                }
                (Notice::NextRun, _) => (),
            }
        })?;
        Ok(mode)
    }

    /// The mode of a session, and the mode before a change that the model does not know. The next call does not give it again.
    pub(super) fn begin_run(&self, session: &Session) -> Result<(String, Option<String>)> {
        let (mode, previous) = self.update(session, |state| state.remove(PREVIOUS))?;
        let previous = match previous {
            Some(Value::String(previous)) if previous != mode => Some(previous),
            _ => None,
        };
        Ok((mode, previous))
    }

    /// Finds the mode or sets the default, and changes the state in the same step.
    fn update<T>(
        &self,
        session: &Session,
        change: impl FnOnce(&mut JsonMap) -> T,
    ) -> Result<(String, T)> {
        self.with_state(session, |state| {
            let mode = state.get(CURRENT).and_then(Value::as_str);
            let mode = mode.and_then(|mode| self.find(mode).ok());
            let mode = mode.unwrap_or_else(|| {
                state.insert(CURRENT.to_owned(), self.start.clone().into());
                // The model must not hear about a change from the default to the default.
                if state.get(PREVIOUS).and_then(Value::as_str) == Some(&self.start) {
                    state.remove(PREVIOUS);
                }
                self.start.clone()
            });
            (mode, change(state))
        })
    }

    fn with_state<T>(
        &self,
        session: &Session,
        change: impl FnOnce(&mut JsonMap) -> T,
    ) -> Result<T> {
        session.update(&self.source_id, |state: &mut Value| {
            if state.is_null() {
                *state = Value::Object(JsonMap::new());
            }
            match state {
                Value::Object(state) => Ok(change(state)),
                other => Err(self.damaged(other)),
            }
        })?
    }

    fn damaged(&self, state: &Value) -> Error {
        let (id, got) = (&self.source_id, type_name(state));
        let text = format!("Session state for source_id '{id}' must be a dict, got {got}.");
        Error::new(ErrorKind::Storage, text)
    }
}

pub(super) fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
