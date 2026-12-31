//! The settings of a memory.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Environment, Session};
use agent_framework_openai::client::TokenCredential;

use super::store::Store;
use super::{FoundryMemory, Inner};
use crate::project::{FoundryProject, FoundryProjectBuilder, setting, settings, wrong};

const PROMPT: &str = "## Memories\nConsider the following memories when answering user questions:";

pub(super) type ScopeOf = Arc<dyn Fn(&Session) -> String + Send + Sync>;
pub(super) type MessageFilter = Arc<dyn Fn(&Message) -> bool + Send + Sync>;

/// Makes a [`FoundryMemory`]. It needs a project, the name of a memory store, and a scope.
#[derive(Default)]
#[must_use = "`build` makes the memory"]
pub struct FoundryMemoryBuilder {
    id: Option<String>,
    store: String,
    scope: Scope,
    prompt: Option<String>,
    update_delay: Option<u32>,
    max_memories: Option<u32>,
    searched: Option<MessageFilter>,
    stored: Option<MessageFilter>,
    given: Option<FoundryProject>,
    project: FoundryProjectBuilder,
}

/// To whom the memories belong.
#[derive(Default)]
enum Scope {
    #[default]
    Missing,
    Fixed(String),
    Of(ScopeOf),
}

impl FoundryMemoryBuilder {
    /// The id of the provider, and the key of its state in a session. The default is `foundry_memory`. An agent with two memories
    /// needs two ids.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The name of the memory store.
    pub fn store(mut self, name: impl Into<String>) -> Self {
        self.store = name.into();
        self
    }

    /// To whom the memories belong, for example the id of a user. Only runs with the same scope see them.
    pub fn scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Scope::Fixed(scope.into());
        self
    }

    /// Finds the scope from the session, so that one agent can serve many users. It runs before and after each run. When it gives an
    /// empty text, the run goes on without memories.
    pub fn scope_of(mut self, scope: impl Fn(&Session) -> String + Send + Sync + 'static) -> Self {
        self.scope = Scope::Of(Arc::new(scope));
        self
    }

    /// The text before the memories in the message to the model.
    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    /// How many seconds the service waits for more messages before it learns from them. The default is 300.
    pub fn update_delay(mut self, seconds: u32) -> Self {
        self.update_delay = Some(seconds);
        self
    }

    /// The highest number of memories for one search. Without it, the service decides.
    pub fn max_memories(mut self, count: u32) -> Self {
        self.max_memories = Some(count);
        self
    }

    /// Searches only with the new messages that this function chooses.
    pub fn search_only(
        mut self,
        is_chosen: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.searched = Some(Arc::new(is_chosen));
        self
    }

    /// Learns only from the messages of a run that this function chooses.
    pub fn store_only(
        mut self,
        is_chosen: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.stored = Some(Arc::new(is_chosen));
        self
    }

    /// Uses a project that exists already. Then the address and the credential of this builder do not count.
    pub fn project(mut self, project: FoundryProject) -> Self {
        self.given = Some(project);
        self
    }

    /// The address of the project. Its variable is `FOUNDRY_PROJECT_ENDPOINT`.
    pub fn project_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.project = self.project.endpoint(endpoint);
        self
    }

    /// Signs in with tokens for Foundry, see [`FoundryProjectBuilder::credential`].
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.project = self.project.credential(credential);
        self
    }

    /// A file with lines like `FOUNDRY_PROJECT_ENDPOINT=...`. It wins over the environment.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.project = self.project.env_file(path);
        self
    }

    /// Other variables than the ones of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.project = self.project.environment(environment);
        self
    }

    /// Makes the memory. No request is sent.
    ///
    /// # Errors
    ///
    /// The address, the credential, the store or the scope is missing.
    pub fn build(self) -> Result<FoundryMemory> {
        let project = match self.given {
            Some(project) => project,
            None => open(self.project)?,
        };
        if self.store.trim().is_empty() {
            return Err(wrong("memory_store_name is required"));
        }
        let scope: ScopeOf = match self.scope {
            Scope::Fixed(scope) if !scope.trim().is_empty() => Arc::new(move |_| scope.clone()),
            Scope::Of(scope) => scope,
            Scope::Missing | Scope::Fixed(_) => return Err(wrong("scope is required")),
        };
        let id = self.id.filter(|id| !id.is_empty());
        let prompt = self.prompt.filter(|prompt| !prompt.is_empty());
        Ok(FoundryMemory(Arc::new(Inner {
            id: id.unwrap_or_else(|| FoundryMemory::DEFAULT_ID.to_owned()),
            store: Store {
                project,
                name: self.store,
            },
            scope,
            prompt: prompt.unwrap_or_else(|| PROMPT.to_owned()),
            update_delay: self.update_delay.unwrap_or(300),
            max_memories: self.max_memories,
            searched: self.searched,
            stored: self.stored,
        })))
    }
}

fn open(builder: FoundryProjectBuilder) -> Result<FoundryProject> {
    let settings = settings(builder.env_file.as_deref(), &builder.environment)?;
    let endpoint = setting(
        builder.endpoint.clone(),
        &settings,
        "FOUNDRY_PROJECT_ENDPOINT",
    );
    if endpoint.is_none_or(|endpoint| endpoint.is_empty()) {
        return Err(wrong(
            "Foundry project endpoint is required. Set via 'project_endpoint' parameter or 'FOUNDRY_PROJECT_ENDPOINT' \
             environment variable.",
        ));
    }
    builder.open(&settings)
}

impl fmt::Debug for FoundryMemoryBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryMemoryBuilder")
            .field("id", &self.id)
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}
