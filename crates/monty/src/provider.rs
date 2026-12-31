//! Gives an agent the tool for Python code in Monty.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result as AgentResult;
use agent_framework_core::{BoxFuture, ContextProvider, DescriptionFormat, StateId, Tool, Turn};
use agent_framework_tools::code_act::parts::{needs_approval, normalize_mount_path};
use agent_framework_tools::sandbox::ToolSet;
use serde_json::{Value, json};

use super::function::Executor;
use super::texts::instructions;
use super::{
    FileMount, MontyError, MontyOptions, MontyRuntime, MountMode, ResourceLimits, WORKSPACE_PATH,
};

#[derive(Debug, Clone, Default)]
struct Registry {
    tools: ToolSet,
    mounts: Vec<FileMount>,
}

/// Adds the tool `execute_code` and its instructions to each run. The program can change the tools and the mounts between runs.
///
/// A run keeps what was there at its start.
#[derive(Debug)]
pub struct MontyCodeActProvider {
    id: Arc<str>,
    executor: Arc<Executor>,
    registry: Mutex<Registry>,
}

impl MontyCodeActProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "monty_codeact";

    /// A provider that runs code in this interpreter. Of two tools with the same name, and of two mounts with the same path, the last one stays.
    ///
    /// # Errors
    ///
    /// The workspace is no folder.
    pub fn new(runtime: Arc<dyn MontyRuntime>, options: MontyOptions) -> Result<Self, MontyError> {
        let workspace = options.workspace_root;
        let workspace = workspace.map(|root| {
            FileMount::new(root, WORKSPACE_PATH).map(|mount| mount.with_mode(MountMode::ReadWrite))
        });
        let executor = Executor {
            runtime,
            additional_properties: options.additional_properties,
            approval: options.approval,
            workspace: workspace.transpose()?,
            limits: options.limits,
            max_tool_calls: options.max_tool_calls,
            max_output_letters: options.max_output_letters,
            max_value_letters: options.max_value_letters,
            capture: options.capture,
            format: options.description_format,
            detailed_errors: options.detailed_errors,
            turns: options.turns,
        };
        let provider = Self {
            id: Self::ID.into(),
            executor: Arc::new(executor),
            registry: Mutex::default(),
        };
        provider.add_tools(options.tools);
        provider.add_file_mounts(options.file_mounts);
        Ok(provider)
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = id.into();
        self
    }

    /// Adds tools that the code can call. A tool takes the place of the one with the same name, and goes to the end. A tool with the name
    /// `execute_code` is left out.
    pub fn add_tools(&self, tools: impl IntoIterator<Item = Tool>) {
        self.registry().tools.add(tools);
    }

    /// The tools that the code can call.
    #[must_use]
    pub fn tools(&self) -> Vec<Tool> {
        self.registry().tools.as_slice().to_vec()
    }

    /// Removes a tool. The answer says whether it was there.
    pub fn remove_tool(&self, name: &str) -> bool {
        self.registry().tools.remove(name)
    }

    /// Removes all tools.
    pub fn clear_tools(&self) {
        self.registry().tools.clear();
    }

    /// Adds mounts. A mount replaces the one with the same path.
    pub fn add_file_mounts(&self, mounts: impl IntoIterator<Item = FileMount>) {
        let mut registry = self.registry();
        for mount in mounts {
            let path = mount.mount_path();
            let mut known = registry.mounts.iter_mut();
            match known.find(|known| known.mount_path() == path) {
                Some(known) => *known = mount,
                None => registry.mounts.push(mount),
            }
        }
    }

    /// The mounts without the workspace.
    #[must_use]
    pub fn file_mounts(&self) -> Vec<FileMount> {
        self.registry().mounts.clone()
    }

    /// Removes a mount by its path for the code. The answer says whether it was there.
    pub fn remove_file_mount(&self, mount_path: &str) -> bool {
        let Ok(path) = normalize_mount_path(mount_path) else {
            return false;
        };
        let mounts = &mut self.registry().mounts;
        let count = mounts.len();
        mounts.retain(|mount| mount.mount_path() != path);
        mounts.len() < count
    }

    /// Removes all mounts but the workspace.
    pub fn clear_file_mounts(&self) {
        self.registry().mounts.clear();
    }

    /// All mounts that the code can use now, with the workspace.
    #[must_use]
    pub fn all_mounts(&self) -> Vec<FileMount> {
        self.mounts_of(&self.registry())
    }

    /// The limits of the interpreter.
    #[must_use]
    pub fn limits(&self) -> &ResourceLimits {
        &self.executor.limits
    }

    /// The tool as a run gets it now.
    #[must_use]
    pub fn tool(&self) -> Tool {
        let registry = self.registry().clone();
        self.tool_of(&registry)
    }

    /// The instructions as a run gets them now. `are_tools_visible` says that the model can also call the tools itself.
    #[must_use]
    pub fn instructions(&self, are_tools_visible: bool) -> String {
        let registry = self.registry().clone();
        self.instructions_of(&registry, are_tools_visible)
    }

    /// What a run has now, as JSON. A run writes it into its session, below the id of the provider.
    #[must_use]
    pub fn state(&self) -> Value {
        let registry = self.registry().clone();
        self.state_of(&registry)
    }

    fn tool_of(&self, registry: &Registry) -> Tool {
        let mounts = self.mounts_of(registry);
        (self.executor).tool(registry.tools.as_slice().into(), mounts.into())
    }

    fn instructions_of(&self, registry: &Registry, are_tools_visible: bool) -> String {
        let mounts = self.mounts_of(registry);
        let tools = registry.tools.as_slice();
        instructions(tools, &mounts, &self.executor.format, are_tools_visible)
    }

    fn state_of(&self, registry: &Registry) -> Value {
        let executor = &self.executor;
        let tools = registry.tools.as_slice();
        let names: Vec<_> = tools.iter().map(Tool::name).collect();
        let approval = if needs_approval(executor.approval, tools) {
            "always_require"
        } else {
            "never_require"
        };
        let format = match &executor.format {
            DescriptionFormat::All(format) => Value::from(format.as_str()),
            DescriptionFormat::ByTool(formats) => formats
                .iter()
                .map(|(name, format)| (name.clone(), Value::from(format.as_str())))
                .collect(),
            _ => Value::Null,
        };
        let mounts: Vec<_> = self
            .mounts_of(registry)
            .iter()
            .map(|mount| {
                json!({
                    "host_path": mount.host_path().to_string_lossy(),
                    "mount_path": mount.mount_path(),
                    "mode": mount.mode().as_str(),
                    "write_bytes_limit": mount.write_limit(),
                })
            })
            .collect();
        let workspace = executor.workspace.as_ref();
        json!({
            "runtime": "monty",
            "approval_mode": approval,
            "include_detailed_errors": executor.detailed_errors,
            "tool_names": names,
            "tool_description_format": format,
            "workspace_root": workspace.map(|mount| mount.host_path().to_string_lossy()),
            "file_mounts": mounts,
            "resource_limits": executor.limits.to_json(),
        })
    }

    fn mounts_of(&self, registry: &Registry) -> Vec<FileMount> {
        let mut mounts = registry.mounts.clone();
        let is_taken = mounts
            .iter()
            .any(|mount| mount.mount_path() == WORKSPACE_PATH);
        if let Some(workspace) = self.executor.workspace.as_ref().filter(|_| !is_taken) {
            mounts.insert(0, workspace.clone());
        }
        mounts
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ContextProvider for MontyCodeActProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.tools().iter().flat_map(Tool::state_ids).collect()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, AgentResult<()>> {
        Box::pin(async move {
            mark_feature_used(features::MONTY);
            let registry = self.registry().clone();
            turn.session.set(&self.id, self.state_of(&registry));
            turn.add_instructions(self.instructions_of(&registry, false));
            turn.add_tool(self.tool_of(&registry));
            Ok(())
        })
    }
}
