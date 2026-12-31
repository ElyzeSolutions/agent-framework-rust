//! Gives the model its notes and the tools for them.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::files::safe_name;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn};

use super::notes::Notes;
use super::texts::INSTRUCTIONS;
use crate::files::FileStore;

/// Lets the model write notes, and find them again in a later run of the session.
///
/// It adds the tools `file_memory_write`, `…_read`, `…_delete`, `…_ls`, `…_grep`, `…_replace` and `…_replace_lines`, instructions,
/// and one message with the list of the notes when there is one. The model can call the tools at the same time: no change is lost.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_harness::FileMemoryProvider;
/// use agent_framework_harness::files::MemoryFileStore;
///
/// let store = Arc::new(MemoryFileStore::new());
/// let for_each_session = FileMemoryProvider::new(store.clone());
/// let for_one_user = FileMemoryProvider::new(store).with_scope("user-7");
/// ```
#[derive(Clone)]
pub struct FileMemoryProvider {
    id: Arc<str>,
    store: Arc<dyn FileStore>,
    instructions: Arc<str>,
    scope: Option<Arc<str>>,
}

impl fmt::Debug for FileMemoryProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("FileMemoryProvider");
        debug.field("id", &self.id).finish_non_exhaustive()
    }
}

impl FileMemoryProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "file_memory";

    /// A provider that gives each session its own notes.
    #[must_use]
    pub fn new(store: Arc<dyn FileStore>) -> Self {
        Self {
            id: Self::ID.into(),
            store,
            instructions: INSTRUCTIONS.into(),
            scope: None,
        }
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the instructions. An empty text keeps the usual ones.
    #[must_use]
    pub fn with_instructions(mut self, instructions: &str) -> Self {
        if !instructions.is_empty() {
            self.instructions = instructions.into();
        }
        self
    }

    /// Gives all sessions with this scope the same notes, for example for a user or a tenant.
    ///
    /// The scope can be any text: two different ones never share a folder. An empty one changes nothing.
    #[must_use]
    pub fn with_scope(mut self, scope: &str) -> Self {
        self.scope = (!scope.is_empty()).then(|| scope.into());
        self
    }

    /// The folder in the store with the notes of a session.
    ///
    /// # Errors
    ///
    /// There is no scope, and the id of the session is empty. The folder would be the whole store, with the notes of all others.
    pub fn folder(&self, session_id: &str) -> Result<String> {
        let key = self.scope.as_deref().unwrap_or(session_id);
        if key.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "FileMemoryProvider requires a memory scope: set one, or run with a session that has an id. Without one, memories \
                 cannot be isolated from other scopes.",
            ));
        }
        Ok(safe_name(key, "~scope-"))
    }
}

impl ContextProvider for FileMemoryProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let folder = self.folder(turn.session.id())?;
            self.store.create_directory(&folder).await?;
            let notes = Notes::new(Arc::clone(&self.store), folder);
            turn.add_instructions(&*self.instructions);
            for tool in notes.tools() {
                turn.add_tool(tool);
            }
            // A damaged list must not stop the run. The next change writes a new one.
            let index = notes.index().await.unwrap_or_else(|error| {
                tracing::warn!(
                    "Could not read memory index; skipping index injection: {}",
                    Telemetry::of(&turn.values).log_text(&error)
                );
                None
            });
            if let Some(index) = index.filter(|index| !index.trim().is_empty()) {
                let text = format!(
                    "The following is your memory index — a list of files you have previously written. You can read any of these \
                     files using the file_memory_read tool.\n\n{index}"
                );
                turn.add_messages(&self.id, [Message::user(text)]);
            }
            Ok(())
        })
    }
}
