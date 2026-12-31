//! Gives an agent the tool for code in Hyperlight.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result as AgentResult;
use agent_framework_core::{BoxFuture, ContextProvider, DescriptionFormat, StateId, Tool, Turn};
use agent_framework_tools::code_act::parts::needs_approval;
use agent_framework_tools::sandbox::ToolSet;
use serde_json::{Value, json};

use super::domains::normalize;
use super::function::{Executor, Reach};
use super::mounts::{normalize_mount_path, real_path};
use super::texts::instructions;
use super::{AllowedDomain, FileMount, HyperlightError, HyperlightOptions, Sandboxes};

#[derive(Debug, Clone, Default)]
struct Registry {
    tools: ToolSet,
    mounts: Vec<FileMount>,
    /// In the order of their names.
    domains: Vec<AllowedDomain>,
}

/// Adds the tool `execute_code` and its instructions to each run. The program can change the tools, the files and the network between runs.
///
/// A run keeps what was there at its start.
#[derive(Debug)]
pub struct HyperlightCodeActProvider {
    id: Arc<str>,
    executor: Arc<Executor>,
    registry: Mutex<Registry>,
}

impl HyperlightCodeActProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "hyperlight_codeact";

    /// A provider that runs code in these sandboxes. Of two tools with the same name, two mounts with the same path, or two rules for the same
    /// host, the last one stays.
    ///
    /// # Errors
    ///
    /// The workspace is no folder, or a limit is zero.
    pub fn new(sandboxes: Sandboxes, options: HyperlightOptions) -> Result<Self, HyperlightError> {
        options.limits.check()?;
        let workspace = options.workspace_root.as_deref().map(real_path);
        let workspace = workspace.transpose()?;
        if workspace.as_ref().is_some_and(|root| !root.is_dir()) {
            let text = "workspace_root must point to an existing directory.";
            return Err(HyperlightError::Options(text.to_owned()));
        }
        let executor = Executor {
            sandboxes,
            additional_properties: options.additional_properties,
            approval: options.approval,
            workspace,
            limits: options.limits,
            format: options.description_format,
            detailed_errors: options.detailed_errors,
        };
        let provider = Self {
            id: Self::ID.into(),
            executor: Arc::new(executor),
            registry: Mutex::default(),
        };
        provider.add_tools(options.tools);
        provider.add_file_mounts(options.file_mounts);
        provider.add_allowed_domains(options.allowed_domains);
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

    /// Adds files and folders. A mount replaces the one with the same path.
    pub fn add_file_mounts(&self, mounts: impl IntoIterator<Item = FileMount>) {
        let mut registry = self.registry();
        for mount in mounts {
            let mut known = registry.mounts.iter_mut();
            match known.find(|known| known.place() == mount.place()) {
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
        let Ok(place) = normalize_mount_path(mount_path) else {
            return false;
        };
        let mounts = &mut self.registry().mounts;
        let count = mounts.len();
        mounts.retain(|mount| mount.place() != place);
        mounts.len() < count
    }

    /// Removes all mounts but the workspace.
    pub fn clear_file_mounts(&self) {
        self.registry().mounts.clear();
    }

    /// Adds places in the network. A rule replaces the one for the same host.
    pub fn add_allowed_domains(&self, domains: impl IntoIterator<Item = AllowedDomain>) {
        let all = &mut self.registry().domains;
        for domain in domains {
            match all.binary_search_by(|known| known.target().cmp(domain.target())) {
                Ok(place) => {
                    all.remove(place);
                    all.insert(place, domain);
                }
                Err(place) => all.insert(place, domain),
            }
        }
    }

    /// The places in the network that the code can reach, in the order of their names.
    #[must_use]
    pub fn allowed_domains(&self) -> Vec<AllowedDomain> {
        self.registry().domains.clone()
    }

    /// Removes a place in the network. The answer says whether it was there.
    pub fn remove_allowed_domain(&self, target: &str) -> bool {
        let Ok(target) = normalize(target) else {
            return false;
        };
        let domains = &mut self.registry().domains;
        let count = domains.len();
        domains.retain(|domain| domain.target() != target);
        domains.len() < count
    }

    /// Takes away the whole network.
    pub fn clear_allowed_domains(&self) {
        self.registry().domains.clear();
    }

    /// The tool as a run gets it now.
    #[must_use]
    pub fn tool(&self) -> Tool {
        let registry = self.registry().clone();
        self.tool_of(registry)
    }

    /// The instructions as a run gets them now. `are_tools_visible` says that the model can also call the tools itself.
    #[must_use]
    pub fn instructions(&self, are_tools_visible: bool) -> String {
        let has_files = self.has_files(&self.registry());
        instructions(has_files, are_tools_visible)
    }

    /// What a run has now, as JSON. A run writes it into its session, below the id of the provider.
    #[must_use]
    pub fn state(&self) -> Value {
        let registry = self.registry().clone();
        self.state_of(&registry)
    }

    fn has_files(&self, registry: &Registry) -> bool {
        self.executor.workspace.is_some() || !registry.mounts.is_empty()
    }

    fn tool_of(&self, registry: Registry) -> Tool {
        self.executor.tool(Reach {
            tools: registry.tools.as_slice().into(),
            mounts: registry.mounts.into(),
            domains: registry.domains,
        })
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
        let mounts = registry.mounts.iter().map(|mount| {
            json!({
                "host_path": mount.host_path().to_string_lossy(),
                "mount_path": mount.mount_path(),
            })
        });
        let domains = registry.domains.iter();
        let domains =
            domains.map(|domain| json!({"target": domain.target(), "methods": domain.methods()}));
        let (guest, limits) = (executor.sandboxes.guest(), &executor.limits);
        let path = guest
            .module_path
            .as_ref()
            .map(|path| path.to_string_lossy());
        let workspace = executor
            .workspace
            .as_ref()
            .map(|root| root.to_string_lossy());
        json!({
            "backend": guest.backend,
            "module": guest.module,
            "module_path": path,
            "approval_mode": approval,
            "include_detailed_errors": executor.detailed_errors,
            "execution_timeout_seconds": limits.execution_time.as_secs_f64(),
            "max_tool_calls": limits.max_tool_calls,
            "max_printed_letters": limits.max_printed_letters,
            "max_input_bytes": limits.max_input_bytes,
            "max_output_files": limits.sandbox.max_output_files,
            "max_output_file_bytes": limits.sandbox.max_output_file_bytes,
            "max_output_total_bytes": limits.sandbox.max_output_total_bytes,
            "heap_bytes": limits.sandbox.heap_bytes,
            "stack_bytes": limits.sandbox.stack_bytes,
            "tool_names": names,
            "tool_description_format": format,
            "filesystem_enabled": self.has_files(registry),
            "workspace_root": workspace,
            "file_mounts": mounts.collect::<Vec<_>>(),
            "network_enabled": !registry.domains.is_empty(),
            "allowed_domains": domains.collect::<Vec<_>>(),
        })
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ContextProvider for HyperlightCodeActProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.tools().iter().flat_map(Tool::state_ids).collect()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, AgentResult<()>> {
        Box::pin(async move {
            mark_feature_used(features::HYPERLIGHT);
            let registry = self.registry().clone();
            turn.session.set(&self.id, self.state_of(&registry));
            turn.add_instructions(instructions(self.has_files(&registry), false));
            turn.add_tool(self.tool_of(registry));
            Ok(())
        })
    }
}
