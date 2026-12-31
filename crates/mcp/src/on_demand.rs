//! The model loads the tools of a server that it needs. So a server with hundreds of tools costs only three at the start.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Session, Tool, ToolBody, ToolContext, ToolError};
use serde_json::{Value, json};

use crate::RemoteKind;
use crate::names::prefixed_name;
use crate::server::{Core, Entry, OnDemand, keys, until_stopped};

const LIST: &str = "list_mcp_tools";
const LOAD: &str = "load_tool";
const UNLOAD: &str = "unload_tool";

/// The names of the three tools, in the order list, load, unload.
fn loader_names(core: &Core) -> [String; 3] {
    let prefix = core.settings.prefix.as_deref();
    [LIST, LOAD, UNLOAD].map(|name| prefixed_name(name, prefix))
}

/// The key in a session for the tools that the model loaded. Its value is a list of names of the server. It starts with `_`, so no screen
/// and no agent below this one can write it.
fn session_key(core: &Core) -> String {
    format!("_mcp.loaded.{}", core.settings.name)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    List,
    Load,
    Unload,
}

struct Loader {
    core: Arc<Core>,
    action: Action,
}

/// The tools that list, load and unload.
pub(crate) fn loaders(core: &Arc<Core>) -> Vec<Tool> {
    let [list, load, unload] = loader_names(core);
    let schema = |verb: &str| {
        json!({
            "type": "object",
            "properties": {
                "tool": {
                    "oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}],
                    "description": format!("The MCP tool name, or MCP tool names, to {verb}."),
                },
            },
            "required": ["tool"],
        })
    };
    let tool = |name, text, schema, action| {
        let core = Arc::clone(core);
        Tool::from_body(name, text, schema, Loader { core, action })
    };
    vec![
        tool(
            list,
            "List the MCP tools that can be loaded from this server.",
            json!({"type": "object", "properties": {}}),
            Action::List,
        ),
        tool(
            load,
            "Load an MCP tool from this server so it can be called on the next iteration.",
            schema("load"),
            Action::Load,
        ),
        tool(
            unload,
            "Unload an MCP tool from this server when it is no longer relevant.",
            schema("unload"),
            Action::Unload,
        ),
    ]
}

/// What the model sees at the start of a run.
pub(crate) fn first_tools(
    core: &Core,
    settings: &OnDemand,
    loaders: &[Tool],
    entries: Vec<Entry>,
    session: Option<&Session>,
) -> Result<Vec<Tool>> {
    let key = session_key(core);
    let loaded = match session {
        Some(session) => session.get::<BTreeSet<String>>(&key)?.unwrap_or_default(),
        None => BTreeSet::new(),
    };
    let is_first = |entry: &Entry| {
        let remote = entry.remote();
        let is_free = loaders.iter().all(|tool| tool.name() != entry.tool.name());
        is_free
            && (remote.names.is_in(&settings.always_load) || loaded.contains(remote.remote_name()))
    };
    let first = entries.into_iter().filter(is_first);
    let mut tools = loaders.to_vec();
    tools.extend(first.map(|entry| entry.tool));
    Ok(tools)
}

/// What the actions need to know in one call.
struct Request<'a> {
    core: &'a Core,
    settings: &'a OnDemand,
    entries: Vec<Entry>,
    loaders: [String; 3],
    live: Vec<Tool>,
}

/// Which entry a name means, or the text for the model when it means none.
type Found<'a> = Result<&'a Entry, String>;

impl Request<'_> {
    fn is_loader(&self, name: &str) -> bool {
        self.loaders.iter().any(|loader| loader == name)
    }

    fn is_always_loaded(&self, entry: &Entry) -> bool {
        entry.remote().names.is_in(&self.settings.always_load)
    }

    /// True when the run has this tool now. A tool of the program with the same name is not this tool.
    fn is_live(&self, entry: &Entry) -> bool {
        let remote = entry.remote();
        self.live.iter().any(|tool| {
            let properties = &tool.spec().additional_properties;
            let has = |key, value: &str| properties.get(key).and_then(Value::as_str) == Some(value);
            tool.name() == entry.tool.name()
                && has(keys::REMOTE_NAME, remote.remote_name())
                && has(keys::SERVER_NAME, &self.core.settings.name)
        })
    }

    fn list(&self) -> Value {
        let entries = self.entries.iter();
        let entries = entries.filter(|entry| !self.is_loader(entry.tool.name()));
        let describe = |entry: &Entry| {
            let spec = entry.tool.spec();
            let is_always_loaded = self.is_always_loaded(entry);
            json!({
                "name": spec.name,
                "remote_name": entry.remote().remote_name(),
                "description": spec.description,
                "parameters": *spec.parameters,
                "approval_mode": if spec.needs_approval { "always_require" } else { "never_require" },
                "loaded": is_always_loaded || self.is_live(entry),
                "always_loaded": is_always_loaded,
            })
        };
        entries.map(describe).collect()
    }

    fn find(&self, name: &str) -> Found<'_> {
        let wanted = BTreeSet::from([name.to_owned()]);
        let is_match =
            |entry: &&Entry| entry.tool.name() == name || entry.remote().names.is_in(&wanted);
        let mut matches = self.entries.iter().filter(is_match);
        let Some(entry) = matches.next() else {
            let names = self.entries.iter().map(|entry| entry.tool.name());
            let names: Vec<_> = names.filter(|name| !self.is_loader(name)).collect();
            let names = if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(", ")
            };
            return Err(format!(
                "MCP tool '{name}' is not available. Available tools: {names}."
            ));
        };
        if matches.next().is_some() {
            return Err(format!("MCP tool name '{name}' is ambiguous."));
        }
        if self.is_loader(entry.tool.name()) {
            let mut loaders = self.loaders.clone();
            loaders.sort();
            return Err(format!(
                "MCP tool '{}' conflicts with progressive disclosure loader tool name(s): {}. Set tool_name_prefix or \
                 exclude the colliding MCP tool.",
                entry.tool.name(),
                loaders.join(", ")
            ));
        }
        Ok(entry)
    }

    /// Finds the entries to load, with a line for the model about each name.
    fn to_load(&self, names: &[String]) -> (Vec<&Entry>, Vec<&Entry>, Vec<String>) {
        let mut chosen: Vec<&Entry> = Vec::new();
        let mut known = Vec::new();
        let mut lines = Vec::new();
        for name in names {
            let entry = match self.find(name) {
                Ok(entry) => entry,
                Err(line) => {
                    lines.push(line);
                    continue;
                }
            };
            let local = entry.tool.name();
            if self.is_live(entry) {
                known.push(entry);
                lines.push(format!("MCP tool '{local}' is already available."));
            } else if chosen.iter().any(|other| other.tool.name() == local) {
                lines.push(format!("MCP tool '{local}' is already queued to load."));
            } else {
                chosen.push(entry);
                lines.push(format!(
                    "Loaded MCP tool '{local}'. It is available on the next model iteration."
                ));
            }
        }
        (chosen, known, lines)
    }

    fn to_unload(&self, names: &[String]) -> (Vec<&Entry>, Vec<String>) {
        let mut chosen: Vec<&Entry> = Vec::new();
        let mut lines = Vec::new();
        for name in names {
            if self.is_loader(name) {
                lines.push(format!("MCP loader tool '{name}' cannot be unloaded."));
                continue;
            }
            let entry = match self.find(name) {
                Ok(entry) => entry,
                Err(line) => {
                    lines.push(line);
                    continue;
                }
            };
            let local = entry.tool.name();
            lines.push(if self.is_always_loaded(entry) {
                format!("MCP tool '{local}' is configured in always_load and cannot be unloaded.")
            } else if chosen.iter().any(|other| other.tool.name() == local) {
                format!("MCP tool '{local}' is already queued to unload.")
            } else if self.is_live(entry) {
                chosen.push(entry);
                format!(
                    "Unloaded MCP tool '{local}'. It will be removed on the next model iteration."
                )
            } else {
                format!("MCP tool '{local}' is not currently loaded.")
            });
        }
        (chosen, lines)
    }
}

/// Reads the argument `tool`: one name or a list of names.
fn names(arguments: &JsonMap) -> Result<Vec<String>> {
    let wrong = |text: &str| Error::new(ErrorKind::ToolExecution, text);
    match arguments.get("tool") {
        Some(Value::String(name)) => Ok(vec![name.clone()]),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(|| wrong("Progressive MCP tool request must contain only strings.")),
        _ => Err(wrong(
            "Progressive MCP tool request must be a string or a list of strings.",
        )),
    }
}

impl Loader {
    async fn run(&self, arguments: &JsonMap, context: &ToolContext) -> Result<String> {
        let core = &self.core;
        let connection = core.connection(&context.values).await?;
        core.load_missing(&connection, &[RemoteKind::Tool, RemoteKind::Prompt])
            .await?;
        let settings = core.settings.on_demand.clone().unwrap_or_default();
        let request = Request {
            core,
            settings: &settings,
            entries: core.visible(&connection.catalog()),
            loaders: loader_names(core),
            live: context.tools.snapshot(),
        };
        if self.action == Action::List {
            return Ok(request.list().to_string());
        }
        let names = names(arguments)?;
        if names.is_empty() {
            return Ok("No MCP tools requested.".to_owned());
        }
        let remote = |entries: &[&Entry]| -> Vec<String> {
            let names = entries
                .iter()
                .map(|entry| entry.remote().remote_name().to_owned());
            names.collect()
        };
        let lines = if self.action == Action::Load {
            let (chosen, known, lines) = request.to_load(&names);
            let tools: Vec<_> = chosen.iter().map(|entry| entry.tool.clone()).collect();
            context
                .tools
                .add(&tools)
                .map_err(|error| Error::new(ErrorKind::ToolExecution, error.message()))?;
            let (chosen, known) = (remote(&chosen), remote(&known));
            self.remember(context, |loaded| {
                loaded.extend(chosen.into_iter().chain(known));
            })?;
            lines
        } else {
            let (chosen, lines) = request.to_unload(&names);
            let locals: Vec<_> = chosen.iter().map(|entry| entry.tool.name()).collect();
            context.tools.remove(&locals);
            let chosen = remote(&chosen);
            self.remember(context, |loaded| {
                loaded.retain(|name| !chosen.contains(name));
            })?;
            lines
        };
        Ok(lines.join("\n"))
    }

    /// Changes what the next run of the session starts with.
    fn remember(
        &self,
        context: &ToolContext,
        change: impl FnOnce(&mut BTreeSet<String>),
    ) -> Result<()> {
        match &context.session {
            Some(session) => session.update(&session_key(&self.core), change),
            None => Ok(()),
        }
    }
}

impl ToolBody for Loader {
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let work = async {
                let text = self.run(&arguments, &context).await?;
                Ok(vec![Content::text(text)])
            };
            until_stopped(&context, work).await
        })
    }
}
