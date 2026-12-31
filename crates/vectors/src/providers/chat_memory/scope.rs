//! To whom memories belong.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::filter::Filter;

/// To whom memories belong. It has at least one name.
///
/// In a search, only the names of the scope count: [`MemoryScope::user`] alone finds what this person said in all sessions of all agents.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryScope {
    #[serde(
        default,
        rename = "applicationId",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) application: Option<String>,
    #[serde(default, rename = "agentId", skip_serializing_if = "Option::is_none")]
    pub(super) agent: Option<String>,
    #[serde(default, rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub(super) session: Option<String>,
    #[serde(default, rename = "userId", skip_serializing_if = "Option::is_none")]
    pub(super) user: Option<String>,
}

/// The id of the person is not in it: a log must not have it by accident.
impl fmt::Debug for MemoryScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryScope")
            .field("application", &self.application)
            .field("agent", &self.agent)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl MemoryScope {
    const EMPTY: Self = Self {
        application: None,
        agent: None,
        session: None,
        user: None,
    };

    /// The memories of one person.
    pub fn user(id: impl Into<String>) -> Self {
        Self::EMPTY.with_user(id)
    }

    /// The memories of one application, of all its users.
    pub fn application(id: impl Into<String>) -> Self {
        Self::EMPTY.with_application(id)
    }

    /// The memories of one agent, of all its users.
    pub fn agent(id: impl Into<String>) -> Self {
        Self::EMPTY.with_agent(id)
    }

    /// The memories of one session.
    pub fn session(id: impl Into<String>) -> Self {
        Self::EMPTY.with_session(id)
    }

    /// Only the ones of this person too.
    #[must_use]
    pub fn with_user(mut self, id: impl Into<String>) -> Self {
        self.user = Some(id.into());
        self
    }

    /// Only the ones of this application too.
    #[must_use]
    pub fn with_application(mut self, id: impl Into<String>) -> Self {
        self.application = Some(id.into());
        self
    }

    /// Only the ones of this agent too.
    #[must_use]
    pub fn with_agent(mut self, id: impl Into<String>) -> Self {
        self.agent = Some(id.into());
        self
    }

    /// Only the ones of this session too.
    #[must_use]
    pub fn with_session(mut self, id: impl Into<String>) -> Self {
        self.session = Some(id.into());
        self
    }

    pub(super) fn user_id(&self) -> &str {
        self.user.as_deref().unwrap_or_default()
    }

    pub(super) fn filter(&self) -> Filter {
        let names = [
            ("ApplicationId", &self.application),
            ("AgentId", &self.agent),
            ("UserId", &self.user),
            ("SessionId", &self.session),
        ];
        let names = names.into_iter();
        Filter::all(names.filter_map(|(field, id)| Some(Filter::eq(field, id.as_deref()?))))
    }
}

/// The scope for writing and the one for reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MemoryScopes {
    /// To whom new memories belong.
    #[serde(rename = "storageScope")]
    pub storage: MemoryScope,
    /// Which memories a search finds.
    #[serde(rename = "searchScope")]
    pub search: MemoryScope,
}

impl MemoryScopes {
    /// The scope for writing and the one for reading.
    #[must_use]
    pub fn new(storage: MemoryScope, search: MemoryScope) -> Self {
        Self { storage, search }
    }
}

/// The same scope for both.
impl From<MemoryScope> for MemoryScopes {
    fn from(scope: MemoryScope) -> Self {
        Self {
            storage: scope.clone(),
            search: scope,
        }
    }
}
