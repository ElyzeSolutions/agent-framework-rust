//! The files that tell the Functions host which functions the app has.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::{Value, json};

/// The name of the input that starts the function.
pub(crate) const REQUEST: &str = "req";
pub(crate) const CONTEXT: &str = "context";
pub(crate) const INPUT: &str = "input";
/// The input with the address of the scheduler.
pub(crate) const CLIENT: &str = "client";
/// The output with the answer over HTTP.
pub(crate) const RESPONSE: &str = "res";

/// The host refuses a longer name of a function.
const LONGEST_NAME: usize = 128;

/// Which key a caller needs. The host checks it before the app sees the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AuthLevel {
    /// No key. Everybody who knows the address can call the function, so something in front of the app must check the caller.
    Anonymous,
    /// The key of the function or of the app.
    #[default]
    Function,
    /// The admin key.
    Admin,
}

impl AuthLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::Function => "function",
            Self::Admin => "admin",
        }
    }
}

/// One function of the app: its name, and the things that start it.
#[derive(Clone, PartialEq, Eq)]
pub struct FunctionDefinition {
    name: String,
    bindings: Vec<Value>,
}

impl FunctionDefinition {
    /// A function that starts with a request over HTTP. `client` adds the address of the scheduler.
    pub(crate) fn http(
        name: &str,
        route: &str,
        method: &str,
        auth: AuthLevel,
        client: bool,
    ) -> Result<Self> {
        let mut bindings = vec![
            json!({
                "name": REQUEST, "type": "httpTrigger", "direction": "in",
                "authLevel": auth.as_str(), "methods": [method], "route": route,
            }),
            json!({"name": RESPONSE, "type": "http", "direction": "out"}),
        ];
        bindings.extend(client.then(durable_client));
        Self::checked(name, bindings)
    }

    /// The code of an entity. `entity` is its name for the scheduler.
    pub(crate) fn entity(entity: &str) -> Result<Self> {
        Self::durable(entity, "entityTrigger", CONTEXT, "entityName")
    }

    /// The code of an orchestration.
    pub(crate) fn orchestration(name: &str) -> Result<Self> {
        Self::durable(name, "orchestrationTrigger", CONTEXT, "orchestration")
    }

    /// The code of a step.
    pub(crate) fn activity(name: &str) -> Result<Self> {
        Self::durable(name, "activityTrigger", INPUT, "activity")
    }

    // The answer of these triggers goes back without an output binding. With one, the host would decode it.
    fn durable(name: &str, kind: &str, input: &str, field: &str) -> Result<Self> {
        let binding = json!({"name": input, "type": kind, "direction": "in", field: name});
        Self::checked(&function_name(name), vec![binding])
    }

    /// A tool of the MCP server of the app.
    pub(crate) fn mcp_tool(
        name: &str,
        tool: &str,
        description: &str,
        properties: &Value,
    ) -> Result<Self> {
        let trigger = json!({
            "name": CONTEXT, "type": "mcpToolTrigger", "direction": "in",
            "toolName": tool, "description": description,
            // The host wants a text here.
            "toolProperties": properties.to_string(),
        });
        Self::checked(name, vec![trigger, durable_client()])
    }

    fn checked(name: &str, bindings: Vec<Value>) -> Result<Self> {
        if name.len() > LONGEST_NAME {
            let start: String = name.chars().take(32).collect();
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("The function name '{start}...' has more than {LONGEST_NAME} characters."),
            ));
        }
        Ok(Self {
            name: name.to_owned(),
            bindings,
        })
    }

    /// The name of the function. The host calls it with this name, and it is the name of its folder.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The inputs and outputs. The first one starts the function.
    #[must_use]
    pub fn bindings(&self) -> &[Value] {
        &self.bindings
    }

    /// The type of the first binding, for example `httpTrigger`.
    #[must_use]
    pub fn trigger(&self) -> &str {
        let kind = self
            .bindings
            .first()
            .and_then(|binding| binding.get("type"));
        kind.and_then(Value::as_str).unwrap_or_default()
    }

    /// The route of a function with HTTP, without the prefix.
    #[must_use]
    pub fn route(&self) -> Option<&str> {
        self.bindings.first()?.get("route")?.as_str()
    }

    /// The content of `function.json`.
    #[must_use]
    pub fn json(&self) -> Value {
        json!({"bindings": self.bindings})
    }

    /// Writes `<folder>/<name>/function.json`. The same file with the same content stays as it is.
    pub(crate) fn write(&self, folder: &Path) -> io::Result<()> {
        let folder = folder.join(&self.name);
        fs::create_dir_all(&folder)?;
        write_if_new(&folder.join("function.json"), &self.json())
    }
}

/// The description of an agent can be long, so `Debug` shows only what the function is.
impl fmt::Debug for FunctionDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FunctionDefinition")
            .field("name", &self.name)
            .field("trigger", &self.trigger())
            .field("route", &self.route())
            .finish_non_exhaustive()
    }
}

fn durable_client() -> Value {
    json!({"name": CLIENT, "type": "durableClient", "direction": "in"})
}

/// A new time of the file would make a running host start again.
pub(crate) fn write_if_new(file: &Path, content: &Value) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(content)?;
    text.push('\n');
    if fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    fs::write(file, text)
}

/// The name of a function: only letters, digits, `_` and `-`, and a letter first.
pub(crate) fn function_name(name: &str) -> String {
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_' || letter == '-';
    let name = name.replace(|letter| !is_letter(letter), "_");
    if name.starts_with(|first: char| first.is_ascii_alphabetic()) {
        name
    } else {
        format!("f{name}")
    }
}

/// `<prefix>-<name>`, for example `http-Weather_Agent`.
pub(crate) fn prefixed_name(prefix: &str, name: &str) -> String {
    let name = name.replace(|letter: char| !letter.is_ascii_alphanumeric(), "_");
    let name = match name.trim_matches('_') {
        "" => "agent".to_owned(),
        name if name.starts_with(|first: char| first.is_ascii_digit()) => format!("agent_{name}"),
        name => name.to_owned(),
    };
    format!("{prefix}-{name}")
}

/// The content of a `host.json` for the app. `program` is the file that the host starts, seen from the folder of the app.
///
/// It names the emulator or the service of the Durable Task Scheduler with the setting `DURABLE_TASK_SCHEDULER_CONNECTION_STRING` and
/// the hub with the setting `TASKHUB_NAME`. The host sends each request as JSON, because the app needs the address of the scheduler
/// with it.
#[must_use]
pub fn host_json(program: &str) -> Value {
    json!({
        "version": "2.0",
        "customHandler": {
            "description": {"defaultExecutablePath": program, "workingDirectory": "", "arguments": []},
            "enableForwardingHttpRequest": false,
        },
        "extensionBundle": {
            "id": "Microsoft.Azure.Functions.ExtensionBundle",
            "version": "[4.38.1, 5.0.0)",
        },
        "extensions": {
            "durableTask": {
                "hubName": "%TASKHUB_NAME%",
                // The app has each version of a workflow that it knows. The host knows no version, and without this word it never gives a
                // run with one to the app.
                "versionMatchStrategy": "None",
                "storageProvider": {
                    "type": "AzureManaged",
                    "connectionStringName": "DURABLE_TASK_SCHEDULER_CONNECTION_STRING",
                    // Without it the scheduler also sends work for functions that only another app of the same hub has.
                    "workItemFilteringEnabled": true,
                },
            },
        },
    })
}
