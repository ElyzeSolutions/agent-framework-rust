//! The tools and prompts of a server that this program knows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError, RwLock};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Tool, ToolRunner, ToolSpec};
use serde_json::Value;

use super::Core;
use super::body::RemoteBody;

use crate::names;
use crate::{ApprovalRule, RemoteKind, RemoteTool};

/// The keys of facts about a tool of a server, in its `additional_properties`.
pub(crate) mod keys {
    pub(crate) const REMOTE_NAME: &str = "_mcp_remote_name";
    pub(crate) const NORMALIZED_NAME: &str = "_mcp_normalized_name";
    pub(crate) const IS_TOOL: &str = "_mcp_is_tool";
    pub(crate) const SERVER_NAME: &str = "_mcp_server_name";
    pub(crate) const SERVER_URL: &str = "_mcp_server_url";
}

/// What the server said last about a tool. The tool reads it at each call, so a run that is open sees a change of `_meta`.
#[derive(Clone)]
pub(crate) struct Definition(Arc<RwLock<Arc<RemoteTool>>>);

impl Definition {
    fn new(remote: RemoteTool) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(remote))))
    }

    pub(crate) fn get(&self) -> Arc<RemoteTool> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn set(&self, remote: Arc<RemoteTool>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = remote;
    }
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) definition: Definition,
    pub(crate) tool: Tool,
    /// The new definition, until the whole catalog is good.
    next: Option<Arc<RemoteTool>>,
}

impl Entry {
    /// The newest definition.
    pub(crate) fn remote(&self) -> Arc<RemoteTool> {
        self.next.clone().unwrap_or_else(|| self.definition.get())
    }
}

/// The entries of one list and the connection that gave them.
#[derive(Clone, Default)]
struct List {
    entries: Vec<Entry>,
    /// The number of the connection that the list comes from. `None`: it was never loaded.
    generation: Option<u64>,
}

#[derive(Clone, Default)]
pub(crate) struct Catalog {
    tools: List,
    prompts: List,
}

impl Catalog {
    const fn list(&self, kind: RemoteKind) -> &List {
        match kind {
            RemoteKind::Tool => &self.tools,
            RemoteKind::Prompt => &self.prompts,
        }
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.tools.entries.iter().chain(&self.prompts.entries)
    }

    pub(crate) fn find(&self, kind: RemoteKind, remote_name: &str) -> Option<Arc<RemoteTool>> {
        let mut entries = self.list(kind).entries.iter();
        entries.find_map(|entry| {
            let remote = entry.remote();
            (remote.remote_name() == remote_name).then_some(remote)
        })
    }

    pub(crate) fn is_loaded(&self, kind: RemoteKind, generation: u64) -> bool {
        self.list(kind).generation == Some(generation)
    }

    /// True when the list comes from a link before this one.
    pub(crate) fn is_older(&self, kind: RemoteKind, generation: u64) -> bool {
        self.list(kind)
            .generation
            .is_some_and(|own| own < generation)
    }

    /// The list needs no load over this link.
    pub(crate) const fn set_loaded(&mut self, kind: RemoteKind, generation: u64) {
        self.set_generation(kind, Some(generation));
    }

    pub(crate) const fn set_generation(&mut self, kind: RemoteKind, generation: Option<u64>) {
        let list = match kind {
            RemoteKind::Tool => &mut self.tools,
            RemoteKind::Prompt => &mut self.prompts,
        };
        list.generation = generation;
    }

    /// Takes out what the server does not list any more. Its names are free for the other list.
    pub(crate) fn forget_missing(&mut self, kind: RemoteKind, definitions: &[JsonMap]) {
        let list = match kind {
            RemoteKind::Tool => &mut self.tools,
            RemoteKind::Prompt => &mut self.prompts,
        };
        let names = definitions
            .iter()
            .filter_map(|one| one.get("name")?.as_str());
        let names: BTreeSet<_> = names.collect();
        let is_listed = |entry: &Entry| names.contains(entry.remote().remote_name());
        list.entries.retain(is_listed);
    }

    /// Gives the new definitions to the tools that runs use already.
    pub(crate) fn publish(&mut self) {
        for entry in self
            .tools
            .entries
            .iter_mut()
            .chain(&mut self.prompts.entries)
        {
            if let Some(remote) = entry.next.take() {
                entry.definition.set(remote);
            }
        }
    }

    /// Makes the next catalog from a complete list of the server. An error changes nothing. What did not change stays the same tool as in
    /// the `old` catalog.
    pub(crate) fn with_list(
        &self,
        old: &Self,
        core: &Arc<Core>,
        kind: RemoteKind,
        definitions: Vec<JsonMap>,
        generation: u64,
        principal: Option<&str>,
    ) -> Result<Self> {
        let remotes = self.read(core, kind, definitions)?;
        let mut next = self.clone();
        let other = match kind {
            RemoteKind::Tool => &mut next.prompts,
            RemoteKind::Prompt => &mut next.tools,
        };
        let others = other.entries.iter().map(Entry::remote);
        let others: Vec<_> = others.collect();
        let names = remotes.iter().chain(others.iter().map(AsRef::as_ref));
        names::check_settings(
            &core.settings.configured_names(),
            names.map(|remote| &remote.names),
        )?;
        let old = &old.list(kind).entries;
        let old: BTreeMap<String, &Entry> = old
            .iter()
            .map(|entry| (entry.remote().remote_name().to_owned(), entry))
            .collect();
        let entries = remotes
            .into_iter()
            .map(|remote| match old.get(remote.remote_name()) {
                Some(entry) if entry.tool.name() == remote.local_name() => {
                    update(core, entry, remote, principal)
                }
                _ => entry(core, remote, principal),
            })
            .collect::<Result<_>>()?;
        let list = List {
            entries,
            generation: Some(generation),
        };
        match kind {
            RemoteKind::Tool => next.tools = list,
            RemoteKind::Prompt => next.prompts = list,
        }
        Ok(next)
    }

    /// Reads the definitions and leaves out what this program cannot use.
    fn read(
        &self,
        core: &Core,
        kind: RemoteKind,
        definitions: Vec<JsonMap>,
    ) -> Result<Vec<RemoteTool>> {
        let prefix = core.settings.prefix.as_deref();
        let mut taken: BTreeMap<String, String> = BTreeMap::new();
        // The name of something in the other list is taken. When it is the same name on the server, the first one stays.
        let other = match kind {
            RemoteKind::Tool => &self.prompts,
            RemoteKind::Prompt => &self.tools,
        };
        for entry in &other.entries {
            let remote = entry.remote();
            taken.insert(
                remote.local_name().to_owned(),
                remote.remote_name().to_owned(),
            );
        }
        let mut remotes = Vec::with_capacity(definitions.len());
        for definition in definitions {
            let remote = match kind {
                RemoteKind::Tool => RemoteTool::tool(definition, prefix),
                RemoteKind::Prompt => RemoteTool::prompt(definition, prefix),
            };
            let Some(remote) = remote else {
                tracing::warn!(
                    server = core.settings.name,
                    "the MCP server lists something without a name"
                );
                continue;
            };
            if remote.needs_task() {
                tracing::warn!(
                    tool = remote.remote_name(),
                    "the MCP tool runs only as a task, and this client leaves it out"
                );
                continue;
            }
            match taken.get(remote.local_name()) {
                Some(first) if kind == RemoteKind::Tool && first != remote.remote_name() => {
                    return Err(collision(first, &remote));
                }
                Some(_) => continue,
                None => {}
            }
            let names = (
                remote.local_name().to_owned(),
                remote.remote_name().to_owned(),
            );
            taken.insert(names.0, names.1);
            remotes.push(remote);
        }
        Ok(remotes)
    }
}

fn collision(first: &str, second: &RemoteTool) -> Error {
    let text = format!(
        "MCP server advertised multiple tools that map to the same local function name: '{first}' and '{}' both map to \
         '{}'.",
        second.remote_name(),
        second.local_name()
    );
    Error::new(ErrorKind::ToolExecution, text)
}

/// A new tool for something of the server.
fn entry(core: &Arc<Core>, remote: RemoteTool, principal: Option<&str>) -> Result<Entry> {
    let needs_approval = core.settings.approval.is_needed(&remote)?;
    let mut spec = ToolSpec::new(
        remote.local_name(),
        remote.description(),
        remote.schema().clone(),
    );
    spec.needs_approval = needs_approval;
    spec.kind = Some("mcp".into());
    spec.additional_properties = properties(core, &remote);
    let definition = Definition::new(remote);
    let body = RemoteBody {
        core: Arc::clone(core),
        definition: definition.clone(),
        principal: principal.map(str::to_owned),
        needs_approval,
    };
    let tool = Tool::from_parts(spec, ToolRunner::Local(Arc::new(body)));
    let tool = match &core.settings.adapt {
        Some(adapt) => adapt(&definition.get(), tool),
        None => tool,
    };
    let tool = described(core, &definition.get(), tool);
    Ok(Entry {
        definition,
        tool,
        next: None,
    })
}

/// The tool with the names of the arguments that the program sets, and with the facts of the guard. It stays the same tool when they are
/// not new.
fn described(core: &Core, remote: &RemoteTool, tool: Tool) -> Tool {
    let forced = core.settings.arguments.forced_for(remote);
    let tool = if forced == tool.spec().forced_arguments {
        tool
    } else {
        tool.change(|spec| spec.forced_arguments = forced)
    };
    let Some(guard) = &core.settings.guard else {
        return tool;
    };
    let mut properties = tool.spec().additional_properties.clone();
    guard.describe(remote, &mut properties);
    if properties == tool.spec().additional_properties {
        return tool;
    }
    tool.change(|spec| spec.additional_properties = properties)
}

fn properties(core: &Core, remote: &RemoteTool) -> JsonMap {
    let mut properties = JsonMap::new();
    let mut set = |key: &str, value: Value| {
        properties.insert(key.to_owned(), value);
    };
    set(keys::REMOTE_NAME, remote.remote_name().into());
    set(
        keys::NORMALIZED_NAME,
        remote.names.normalized.as_str().into(),
    );
    if remote.kind() == RemoteKind::Tool {
        set(keys::IS_TOOL, true.into());
    }
    set(keys::SERVER_NAME, core.settings.name.as_str().into());
    if let Some(url) = core.url() {
        set(keys::SERVER_URL, url.into());
    }
    properties
}

/// Keeps the tool when nothing changed that the model or the loop sees. So changes of the program on the tool stay.
fn update(
    core: &Arc<Core>,
    old: &Entry,
    remote: RemoteTool,
    principal: Option<&str>,
) -> Result<Entry> {
    let spec = old.tool.spec();
    // The lists give the same answer for the same name. Only a function can change its mind, and then the tool is another one: a run
    // that still has the old one must not call it without a yes.
    if let ApprovalRule::Decide(decide) = &core.settings.approval
        && decide(&remote)? != spec.needs_approval
    {
        return entry(core, remote, principal);
    }
    let before = old.definition.get();
    let has_new_text = before.description() != remote.description();
    let has_new_schema = before.schema() != remote.schema();
    let mut tool = old.tool.clone();
    if has_new_text || has_new_schema {
        tool = tool.change(|spec| {
            if has_new_text {
                remote.description().clone_into(&mut spec.description);
            }
            if has_new_schema {
                spec.parameters = Arc::new(remote.schema().clone());
            }
        });
    }
    let tool = described(core, &remote, tool);
    Ok(Entry {
        definition: old.definition.clone(),
        tool,
        next: Some(Arc::new(remote)),
    })
}
