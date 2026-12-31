//! Gives an agent the tool for local Python code.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, Result as AgentResult};
use agent_framework_core::{BoxFuture, ContextProvider, StateId, Tool, Turn};

use super::function::Executor;
use super::mounts::normalize_mount_path;
use super::texts::INSTRUCTIONS;
use super::{CodeActError, CodeActOptions, FileMount};

#[derive(Default)]
struct Registry {
    tools: Vec<Tool>,
    mounts: Vec<FileMount>,
    is_closed: bool,
}

/// Adds the tool `execute_code` and its instructions to each run. The program can change the tools and the mounts between runs.
///
/// A run keeps what was there at its start. The code runs with all the rights of this program. The check before the run stops the usual
/// mistakes and no attack, so use it inside of a container or another sandbox.
pub struct CodeActProvider {
    id: Arc<str>,
    executor: Arc<Executor>,
    registry: Mutex<Registry>,
}

impl CodeActProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "local_code_act";

    /// A provider that uses this Python program. Of two tools with the same name, and of two mounts with the same path, the last one stays.
    ///
    /// # Errors
    ///
    /// `python` is no full path of a file, or a mount does not exist.
    pub fn new(python: impl Into<PathBuf>, options: CodeActOptions) -> Result<Self, CodeActError> {
        let provider = Self {
            id: Self::ID.into(),
            executor: Arc::new(Executor::new(python.into(), &options)?),
            registry: Mutex::default(),
        };
        provider.add_tools(options.tools)?;
        provider.add_file_mounts(options.file_mounts)?;
        Ok(provider)
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Adds tools that the code can call. A tool replaces the one with the same name.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn add_tools(&self, tools: impl IntoIterator<Item = Tool>) -> Result<(), CodeActError> {
        let mut registry = self.open()?;
        for tool in tools {
            put(&mut registry.tools, tool, |one, other| {
                one.name() == other.name()
            });
        }
        Ok(())
    }

    /// The tools that the code can call.
    #[must_use]
    pub fn tools(&self) -> Vec<Tool> {
        self.registry().tools.clone()
    }

    /// Removes tools by their names. An unknown name changes nothing.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn remove_tools(&self, names: &[&str]) -> Result<(), CodeActError> {
        let mut registry = self.open()?;
        registry.tools.retain(|tool| !names.contains(&tool.name()));
        Ok(())
    }

    /// Removes all tools.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn clear_tools(&self) -> Result<(), CodeActError> {
        self.open()?.tools.clear();
        Ok(())
    }

    /// Adds mounts. A mount replaces the one with the same path.
    ///
    /// # Errors
    ///
    /// The provider is closed, or a mount does not exist. Then no mount changes.
    pub fn add_file_mounts(
        &self,
        mounts: impl IntoIterator<Item = FileMount>,
    ) -> Result<(), CodeActError> {
        let mounts = mounts.into_iter().map(|mount| mount.normalized());
        let mounts = mounts.collect::<Result<Vec<_>, _>>()?;
        let mut registry = self.open()?;
        for mount in mounts {
            put(&mut registry.mounts, mount, |one, other| {
                one.mount_path() == other.mount_path()
            });
        }
        Ok(())
    }

    /// The mounts.
    #[must_use]
    pub fn file_mounts(&self) -> Vec<FileMount> {
        self.registry().mounts.clone()
    }

    /// Removes mounts by their paths for the model. An unknown path changes nothing.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn remove_file_mounts(&self, mount_paths: &[&str]) -> Result<(), CodeActError> {
        let paths = mount_paths
            .iter()
            .filter_map(|path| normalize_mount_path(path).ok());
        let paths: Vec<_> = paths.collect();
        let mut registry = self.open()?;
        registry
            .mounts
            .retain(|mount| !paths.iter().any(|path| path == mount.mount_path()));
        Ok(())
    }

    /// Removes all mounts.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn clear_file_mounts(&self) -> Result<(), CodeActError> {
        self.open()?.mounts.clear();
        Ok(())
    }

    /// The tool as a run gets it now.
    ///
    /// # Errors
    ///
    /// The provider is closed.
    pub fn tool(&self) -> Result<Tool, CodeActError> {
        let registry = self.open()?;
        let (tools, mounts) = (registry.tools.clone(), registry.mounts.clone());
        drop(registry);
        Ok(self.executor.tool(tools, mounts))
    }

    /// Ends the use of the provider. Changes and new runs are errors from now on. Code that runs already goes on.
    pub fn close(&self) {
        self.registry().is_closed = true;
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self) -> Result<MutexGuard<'_, Registry>, CodeActError> {
        let registry = self.registry();
        if registry.is_closed {
            return Err(CodeActError::Closed);
        }
        Ok(registry)
    }
}

/// Replaces the same item, or adds it at the end.
fn put<T>(list: &mut Vec<T>, item: T, is_same: impl Fn(&T, &T) -> bool) {
    match list.iter_mut().find(|known| is_same(known, &item)) {
        Some(known) => *known = item,
        None => list.push(item),
    }
}

impl fmt::Debug for CodeActProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registry = self.registry();
        f.debug_struct("CodeActProvider")
            .field("id", &self.id)
            .field("tools", &registry.tools)
            .field("mounts", &registry.mounts)
            .field("is_closed", &registry.is_closed)
            .finish_non_exhaustive()
    }
}

impl ContextProvider for CodeActProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.tools().iter().flat_map(Tool::state_ids).collect()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, AgentResult<()>> {
        Box::pin(async move {
            turn.add_tool(self.tool().map_err(Error::other)?);
            turn.add_instructions(INSTRUCTIONS);
            Ok(())
        })
    }
}
