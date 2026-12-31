//! Whose memories they are.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};

use crate::Mem0Service;

/// Whose memories they are. An empty id, or one of white space only, counts as missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct MemoryScope {
    /// The application. Only the platform of Mem0 knows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_id: Option<String>,
    /// The agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// The conversation. Without it, memories hold in all conversations. That is what most programs want.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// The person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

impl MemoryScope {
    /// Nobody. Add at least one id.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The memories of a person.
    pub fn user(id: impl Into<String>) -> Self {
        Self::new().with_user(id)
    }

    /// Sets the person.
    #[must_use]
    pub fn with_user(mut self, id: impl Into<String>) -> Self {
        self.user_id = Some(id.into());
        self
    }

    /// Sets the agent.
    #[must_use]
    pub fn with_agent(mut self, id: impl Into<String>) -> Self {
        self.agent_id = Some(id.into());
        self
    }

    /// Sets the application.
    #[must_use]
    pub fn with_application(mut self, id: impl Into<String>) -> Self {
        self.application_id = Some(id.into());
        self
    }

    /// Sets the conversation.
    #[must_use]
    pub fn with_thread(mut self, id: impl Into<String>) -> Self {
        self.thread_id = Some(id.into());
        self
    }

    /// The ids that are set, under the names of Mem0.
    pub(crate) fn ids(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let ids = [
            (APP, &self.application_id),
            (AGENT, &self.agent_id),
            (RUN, &self.thread_id),
            (USER, &self.user_id),
        ];
        ids.into_iter().filter_map(|(name, id)| {
            let id = id.as_deref().filter(|id| !id.trim().is_empty())?;
            Some((name, id))
        })
    }

    /// True without any id.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids().next().is_none()
    }

    /// The scope as filters of Mem0. A memory must fit all of them.
    #[must_use]
    pub fn filters(&self) -> JsonMap {
        let ids = self.ids();
        ids.map(|(name, id)| (name.to_owned(), id.into())).collect()
    }

    /// The filters of each search. A memory must fit all filters of a search, so one search with a person and an agent would miss what
    /// belongs to only one of them. So each of them gets a search of its own. The application and the conversation make each search
    /// smaller.
    pub(crate) fn searches(&self) -> Vec<JsonMap> {
        let all = self.filters();
        let one = |owner: &str| {
            let mut filters = all.clone();
            filters.retain(|name, _| name == owner || (name != USER && name != AGENT));
            filters
        };
        let owners = [USER, AGENT].into_iter();
        let searches: Vec<_> = owners.filter(|id| all.contains_key(*id)).map(one).collect();
        if searches.is_empty() && !all.is_empty() {
            return vec![all];
        }
        searches
    }
}

const APP: &str = "app_id";
const AGENT: &str = "agent_id";
const RUN: &str = "run_id";
const USER: &str = "user_id";

/// Where a run stores memories, and where it looks for them.
///
/// The second never follows from the first. An agent that many people use stores each memory with its own id, and a search with this id
/// would give one person the memories of another one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MemoryScopes {
    /// New memories get these ids.
    #[serde(default)]
    pub storage: MemoryScope,
    /// A run looks for memories with these ids. Without them it finds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<MemoryScope>,
}

impl MemoryScopes {
    /// Stores memories here, and looks for none.
    #[must_use]
    pub fn new(storage: MemoryScope) -> Self {
        Self {
            storage,
            search: None,
        }
    }

    /// Looks for memories here.
    #[must_use]
    pub fn with_search(mut self, search: MemoryScope) -> Self {
        self.search = Some(search);
        self
    }

    /// Checks the ids. The provider does it in each run; a program can do it at its start.
    ///
    /// # Errors
    ///
    /// A scope has no id, or the service does not know applications.
    pub fn check(&self, service: Mem0Service) -> Result<()> {
        let search = self.search.as_ref();
        if self.storage.is_empty() || search.is_some_and(MemoryScope::is_empty) {
            return Err(no_id());
        }
        let has_application = |scope: &MemoryScope| scope.ids().any(|(name, _)| name == APP);
        let is_known = service == Mem0Service::Platform;
        if !is_known && (has_application(&self.storage) || search.is_some_and(has_application)) {
            return Err(no_application());
        }
        Ok(())
    }
}

/// Without any id, a request would mean the memories of all people.
pub(crate) fn no_id() -> Error {
    let text =
        "At least one of the filters agent_id, user_id, application_id or thread_id is required.";
    Error::new(ErrorKind::InvalidValue, text)
}

pub(crate) fn no_application() -> Error {
    let text = "The application_id is not supported by a server of your own: it knows only the user, the agent and the conversation. \
                Remove it, or use the platform of Mem0.";
    Error::new(ErrorKind::InvalidValue, text)
}

/// Refuses filters that the service would not use as a border between people.
pub(crate) fn check_filters(service: Mem0Service, filters: &JsonMap) -> Result<()> {
    if filters.is_empty() {
        return Err(no_id());
    }
    if service == Mem0Service::SelfHosted && filters.contains_key(APP) {
        return Err(no_application());
    }
    Ok(())
}
