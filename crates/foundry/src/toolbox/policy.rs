//! What a toolbox says about the approval of its tools.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_mcp::{RemoteKind, RemoteTool};
use serde_json::Value;

/// Reads `_meta.tool_configuration.require_approval` of a tool. `true`: a person must say yes before each call.
///
/// The rule is `always`, `never`, or an object with a filter for each of them. A filter has the names of tools in `tool_names`, with or
/// without the label of their server. When both fit, `always` wins, and a tool that fits no filter needs an approval. So does a tool without
/// a rule. A filter `never` with `read_only` frees no tool, because nobody checks whether a tool only reads.
///
/// This is the default of a toolbox. Use it in [`Approval::try_decide`](agent_framework_mcp::ApprovalRule::try_decide) for a rule of your own
/// around it. It is made for Foundry: another server can write anything here.
///
/// # Errors
///
/// The rule has another form.
pub fn metadata_needs_approval(tool: &RemoteTool) -> Result<bool> {
    if tool.kind() == RemoteKind::Prompt {
        return Ok(false);
    }
    let name = tool.remote_name();
    let configuration = match tool.meta().and_then(|meta| meta.get("tool_configuration")) {
        None => return Ok(true),
        Some(Value::Object(configuration)) => configuration,
        Some(_) => return Err(invalid("tool_configuration", name)),
    };
    let Some(rule) = configuration.get("require_approval") else {
        return Ok(true);
    };
    let filters = match rule {
        Value::String(rule) if rule == "always" => return Ok(true),
        Value::String(rule) if rule == "never" => return Ok(false),
        Value::Object(filters) if !filters.is_empty() && has_only(filters, ["always", "never"]) => {
            filters
        }
        _ => return Err(invalid("require_approval", name)),
    };
    let label = configuration.get("server_label").and_then(Value::as_str);
    let fits = |key: &str| {
        let filter = filters.get(key);
        filter.map_or(Ok(false), |filter| {
            fits(filter, name, label, key == "always")
        })
    };
    // Both filters are read, so a mistake in one of them never stays unseen.
    let (always, never) = (fits("always")?, fits("never")?);
    Ok(always || !never)
}

fn fits(filter: &Value, name: &str, label: Option<&str>, is_strict: bool) -> Result<bool> {
    let wrong = || {
        let text = format!("Invalid Foundry Toolbox approval filter for tool '{name}'.");
        Error::new(ErrorKind::ToolExecution, text)
    };
    let filter = filter
        .as_object()
        .filter(|filter| has_only(filter, ["tool_names", "read_only"]))
        .ok_or_else(wrong)?;
    let short = label
        .filter(|label| !label.is_empty())
        .and_then(|label| name.strip_prefix(label)?.strip_prefix("___"));
    let has_name = match filter.get("tool_names") {
        None | Some(Value::Null) => true,
        Some(Value::Array(names)) => {
            let mut has_name = false;
            for one in names {
                let one = one.as_str().filter(|one| !one.is_empty());
                let one = one.ok_or_else(wrong)?;
                has_name |= one == name || Some(one) == short;
            }
            has_name
        }
        Some(_) => return Err(wrong()),
    };
    let says_read_only = match filter.get("read_only") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(_)) => true,
        Some(_) => return Err(wrong()),
    };
    // Only the toolbox says that a tool just reads. That can make a rule stricter, never weaker.
    Ok(has_name && (!says_read_only || is_strict))
}

fn has_only(object: &JsonMap, keys: [&str; 2]) -> bool {
    object.keys().all(|key| keys.contains(&key.as_str()))
}

fn invalid(what: &str, name: &str) -> Error {
    let text = format!("Invalid Foundry Toolbox {what} for tool '{name}'.");
    Error::new(ErrorKind::ToolExecution, text)
}
