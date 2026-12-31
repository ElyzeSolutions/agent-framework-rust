//! Contents that the model does not see.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::scope::{Scope, damaged, decode, encode, read_label, section, section_mut};
use crate::{Label, VariableReference};

pub(crate) const VARIABLES: &str = "variables";
pub(crate) const VARIABLE_METADATA: &str = "variable_metadata";
pub(crate) const FUNCTION_NAME: &str = "function_name";

/// The hidden contents of one [`Scope`].
///
/// The id of a content is not a secret, so each content names its owner. A content of another owner does not exist here.
///
/// ```
/// use agent_framework_security::{Label, VariableStore};
///
/// let store = VariableStore::standalone();
/// let id = store.store("a text of a stranger", &Label::untrusted())?;
/// assert_eq!(store.get(&id)?.unwrap().content, "a text of a stranger");
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct VariableStore(Scope);

/// A hidden content. It has no `Debug`, because nothing may write it into a log.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct Variable {
    /// The content.
    pub content: Value,
    /// The label of the content.
    pub label: Label,
}

impl VariableStore {
    /// A store that no session keeps.
    #[must_use]
    pub fn standalone() -> Self {
        Self(Scope::standalone())
    }

    pub(crate) const fn of(scope: Scope) -> Self {
        Self(scope)
    }

    /// Hides a content. The answer is its id.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn store(&self, content: impl Into<Value>, label: &Label) -> Result<String> {
        self.put(&content.into(), label, None)
    }

    /// Hides a content and makes the reference for the model. The reference has no notes of the label: they can be a text of a
    /// stranger.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn hide(&self, content: impl Into<Value>, label: &Label) -> Result<VariableReference> {
        let id = self.store(content, label)?;
        Ok(VariableReference::new(id, label.without_metadata()))
    }

    /// Stores a content, and what is known about its origin.
    pub(crate) fn put(
        &self,
        content: &Value,
        label: &Label,
        origin: Option<JsonMap>,
    ) -> Result<String> {
        let digits = Uuid::new_v4().simple().to_string();
        let id: String = "var_".chars().chain(digits.chars().take(16)).collect();
        let entry = Map::from_iter([
            ("owner".to_owned(), Value::from(self.0.id())),
            ("content".to_owned(), encode(content)?),
            ("security_label".to_owned(), encode(label)?),
        ]);
        self.0.change(|state| {
            if let Some(origin) = origin {
                section_mut(state, VARIABLE_METADATA)?.insert(id.clone(), origin.into());
            }
            section_mut(state, VARIABLES)?.insert(id.clone(), entry.into());
            Ok(())
        })?;
        Ok(id)
    }

    /// A content and its label. `None`: this scope does not have it.
    ///
    /// # Errors
    ///
    /// The state of the session, or this content, cannot be read.
    pub fn get(&self, id: &str) -> Result<Option<Variable>> {
        self.0.look(|state| {
            let Some(entry) = self.owned(state, id)? else {
                return Ok(None);
            };
            let part = |name| entry.get(name).ok_or_else(|| damaged(name));
            Ok(Some(Variable {
                label: read_label(part("security_label")?)?,
                content: decode(part("content")?, "content")?,
            }))
        })
    }

    /// What is known about the origin of a content, for example the name of the tool.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn metadata(&self, id: &str) -> Result<Option<JsonMap>> {
        self.0.look(|state| {
            if self.owned(state, id)?.is_none() {
                return Ok(None);
            }
            let all = section(state, VARIABLE_METADATA)?;
            Ok(all.and_then(|all| all.get(id)?.as_object().cloned()))
        })
    }

    /// The tool that gave the content.
    pub(crate) fn origin(&self, id: &str) -> Result<Option<String>> {
        let metadata = self.metadata(id)?;
        let name =
            metadata.and_then(|metadata| metadata.get(FUNCTION_NAME)?.as_str().map(str::to_owned));
        Ok(name)
    }

    /// True when this scope has the content.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn contains(&self, id: &str) -> Result<bool> {
        self.0.look(|state| Ok(self.owned(state, id)?.is_some()))
    }

    /// The ids of all contents of this scope.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn ids(&self) -> Result<Vec<String>> {
        self.0.look(|state| {
            let all = section(state, VARIABLES)?.into_iter().flatten();
            let own = all.filter(|(_, entry)| self.is_owner(entry));
            Ok(own.map(|(id, _)| id.clone()).collect())
        })
    }

    /// Removes all contents of this scope.
    ///
    /// # Errors
    ///
    /// The state of the session cannot be read.
    pub fn clear(&self) -> Result<()> {
        let own = self.ids()?;
        self.0.change(|state| {
            for name in [VARIABLES, VARIABLE_METADATA] {
                let section = section_mut(state, name)?;
                for id in &own {
                    section.remove(id);
                }
            }
            Ok(())
        })
    }

    fn is_owner(&self, entry: &Value) -> bool {
        entry.get("owner").and_then(Value::as_str) == Some(self.0.id())
    }

    pub(crate) fn owned<'a>(&self, state: &'a JsonMap, id: &str) -> Result<Option<&'a Value>> {
        let entry = section(state, VARIABLES)?.and_then(|all| all.get(id));
        let own = entry.filter(|entry| self.is_owner(entry));
        if entry.is_some() && own.is_none() {
            tracing::warn!("Refused a hidden content of a different security scope.");
        }
        Ok(own)
    }
}
