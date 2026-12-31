//! Shell commands: the ones that this program ran, and the ones that the service ran.

use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, FunctionResult, JsonMap, Letters, Result, ShellResult,
    spaced_json,
};
use serde_json::Value;

use super::item::{Item, fact, is_set, raw_item};

const REMOTE_OUTPUT: &str = "shell_call_output";
const LOCAL_OUTPUT: &str = "local_shell_call_output";

/// The type of the item behind a call of the local shell tool.
pub(super) fn replayed_call(content: &Content) -> Option<&'static str> {
    match output_type(content)? {
        REMOTE_OUTPUT => Some("shell_call"),
        LOCAL_OUTPUT => Some("local_shell_call"),
        _ => None,
    }
}

fn output_type(content: &Content) -> Option<&str> {
    let properties = &content.additional_properties;
    let old = "openai.responses.shell.output_type";
    fact(properties, "shell_output_type", old)?.as_str()
}

/// The result of a command that the service ran.
pub(super) fn result(content: &Content, result: &ShellResult) -> Result<Value> {
    let is_empty = result.outputs.as_ref().is_some_and(Vec::is_empty);
    match result.call_id.as_deref() {
        Some(id) if !id.is_empty() && is_empty && content.raw.is_empty() => {
            let item = Item::new(REMOTE_OUTPUT)
                .with("call_id", id)
                .with("output", Vec::<Value>::new())
                .maybe("max_output_length", result.max_output_length);
            Ok(item.into())
        }
        id => replay(content, id, REMOTE_OUTPUT),
    }
}

/// Sends an item of the service back as it came. An item that is not complete cannot be repaired.
pub(super) fn replay(content: &Content, call_id: Option<&str>, kind: &str) -> Result<Value> {
    let is_same = |raw: &&JsonMap| {
        let id = raw.get("call_id").and_then(Value::as_str);
        id.is_some_and(|id| !id.is_empty()) && id == call_id && is_complete(raw, kind)
    };
    if let Some(raw) = raw_item(content).filter(is_same) {
        return Ok(Value::Object(raw.clone()));
    }
    let id = call_id.map_or_else(|| "None".to_owned(), |id| format!("'{id}'"));
    let text = format!(
        "Stateless replay cannot reconstruct {kind} for shell call {id}. Use service-side continuation or preserve the original \
         provider response item."
    );
    Err(Error::new(ErrorKind::ChatClientInvalidRequest, text))
}

fn is_complete(raw: &JsonMap, kind: &str) -> bool {
    let has_text = |map: &JsonMap, key: &str| map.get(key).is_some_and(Value::is_string);
    let has_texts = |map: &JsonMap, key: &str| {
        let list = map.get(key).and_then(Value::as_array);
        list.is_some_and(|list| list.iter().all(Value::is_string))
    };
    let status = raw.get("status").and_then(Value::as_str);
    let has_status = matches!(status, Some("in_progress" | "completed" | "incomplete"));
    let action = raw.get("action").and_then(Value::as_object);
    let has_work = match kind {
        "shell_call" => action.is_some_and(|action| has_texts(action, "commands")),
        "local_shell_call" => action.is_some_and(|action| {
            action.get("type") == Some(&"exec".into())
                && has_texts(action, "command")
                && action.get("env").is_some_and(Value::is_object)
        }),
        _ => raw
            .get("output")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().all(is_output)),
    };
    raw.get("type") == Some(&kind.into()) && has_text(raw, "id") && has_status && has_work
}

fn is_output(output: &Value) -> bool {
    let has_text = |key: &str| output.get(key).is_some_and(Value::is_string);
    let outcome = output.get("outcome");
    let field = |key: &str| outcome.and_then(|outcome| outcome.get(key));
    let has_outcome = match field("type").and_then(Value::as_str) {
        Some("exit") => field("exit_code").is_some_and(Value::is_i64),
        Some("timeout") => true,
        _ => false,
    };
    has_text("stdout") && has_text("stderr") && has_outcome
}

/// The result of a command that this program ran for the service. Nothing here says why a tool failed.
pub(super) fn local_output(content: &Content, result: &FunctionResult) -> Option<Value> {
    let kind = output_type(content)?;
    if kind == REMOTE_OUTPUT {
        let item = Item::new(REMOTE_OUTPUT)
            .with("call_id", result.call_id.as_str())
            .with("output", outputs(result));
        return Some(item.into());
    }
    let properties = &content.additional_properties;
    let old = "openai.responses.local_shell.call_item_id";
    let id = fact(properties, "local_shell_call_item_id", old).filter(|id| is_set(id))?;
    (kind == LOCAL_OUTPUT).then(|| {
        Item::new(LOCAL_OUTPUT)
            .with("id", id.clone())
            .with("output", local_text(result))
            .into()
    })
}

/// What the program gave: one object for each command.
fn payloads(result: &FunctionResult) -> Vec<JsonMap> {
    if let Some(Value::Object(map)) = &result.result {
        return vec![map.clone()];
    }
    structured(result.items.as_deref().unwrap_or_default()).unwrap_or_else(|| {
        let text = result.result.as_ref().filter(|value| !value.is_null());
        vec![JsonMap::from_iter([(
            "stdout".to_owned(),
            text.map_or_default(plain_text).into(),
        )])]
    })
}

fn structured(items: &[Content]) -> Option<Vec<JsonMap>> {
    let outputs: Option<Vec<_>> = items
        .iter()
        .map(|item| match &item.kind {
            ContentKind::ShellOutput(output) => Some(output),
            _ => None,
        })
        .collect();
    if let Some(outputs) = outputs.filter(|outputs| !outputs.is_empty()) {
        let payload = |output: &agent_framework_core::types::ShellOutput| {
            payload(
                output.stdout.as_deref().unwrap_or_default().to_owned(),
                output.stderr.as_deref().unwrap_or_default(),
                output.exit_code,
                output.timed_out == Some(true),
            )
        };
        return Some(outputs.into_iter().map(payload).collect());
    }
    let [item] = items else { return None };
    item.as_text()?;
    let properties = &item.additional_properties;
    let stdout = properties.get("stdout")?.as_str()?;
    let stderr = properties.get("stderr")?.as_str()?;
    let exit_code = properties.get("exit_code")?.as_i64()?;
    let timed_out = properties.get("timed_out")?.as_bool()?;
    let is_cut = match properties.get("truncated") {
        None => false,
        Some(value) => value.as_bool()?,
    };
    let stdout = match (is_cut, stdout) {
        (false, text) => text.to_owned(),
        (true, "") => "[output truncated]".to_owned(),
        (true, text) => format!("{text}\n[output truncated]"),
    };
    Some(vec![payload(stdout, stderr, Some(exit_code), timed_out)])
}

fn payload(stdout: String, stderr: &str, exit_code: Option<i64>, timed_out: bool) -> JsonMap {
    let mut out = JsonMap::new();
    out.insert("stdout".to_owned(), stdout.into());
    out.insert("stderr".to_owned(), stderr.into());
    if let Some(code) = exit_code {
        out.insert("exit_code".to_owned(), code.into());
    }
    out.insert("timed_out".to_owned(), timed_out.into());
    out
}

fn default_code(result: &FunctionResult) -> i64 {
    i64::from(result.exception.is_some())
}

fn has_timed_out(payload: &JsonMap) -> bool {
    payload.get("timed_out").is_some_and(is_set)
}

fn local_text(result: &FunctionResult) -> String {
    let mut payloads = payloads(result);
    let mut payload = if payloads.len() == 1 {
        payloads.remove(0)
    } else {
        let outputs: Vec<_> = payloads.into_iter().map(Value::Object).collect();
        JsonMap::from_iter([("output".to_owned(), outputs.into())])
    };
    if !payload.contains_key("exit_code") && !has_timed_out(&payload) {
        payload.insert("exit_code".to_owned(), default_code(result).into());
    }
    spaced_json(&Value::Object(payload), Letters::Unicode, false)
}

fn outputs(result: &FunctionResult) -> Vec<Value> {
    let payloads = payloads(result);
    // The tool gave the form of the service already.
    if let [payload] = payloads.as_slice()
        && let Some(Value::Array(direct)) = payload.get("output")
        && direct.iter().all(Value::is_object)
    {
        return direct.clone();
    }
    let output = |payload: JsonMap| {
        let text = |key: &str| {
            let value = payload.get(key).filter(|value| !value.is_null());
            value.map_or_default(plain_text)
        };
        let mut outcome = JsonMap::new();
        if has_timed_out(&payload) {
            outcome.insert("type".to_owned(), "timeout".into());
        } else {
            let code = payload.get("exit_code").and_then(whole_number);
            let code = code.unwrap_or_else(|| default_code(result));
            outcome.insert("type".to_owned(), "exit".into());
            outcome.insert("exit_code".to_owned(), code.into());
        }
        let mut out = JsonMap::new();
        out.insert("stdout".to_owned(), text("stdout").into());
        out.insert("stderr".to_owned(), text("stderr").into());
        out.insert("outcome".to_owned(), outcome.into());
        Value::Object(out)
    };
    payloads.into_iter().map(output).collect()
}

/// A code can come as a number, a text or a boolean.
fn whole_number(value: &Value) -> Option<i64> {
    // The first float that is too large.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    match value {
        Value::Bool(is_true) => Some(i64::from(*is_true)),
        Value::String(text) => text.trim().parse().ok(),
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a code with a fraction loses it, and the check keeps the number inside of the range"
        )]
        number => number.as_i64().or_else(|| {
            let code = number.as_f64()?;
            (-LIMIT..LIMIT).contains(&code).then_some(code as i64)
        }),
    }
}

fn plain_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => spaced_json(other, Letters::Unicode, false),
    }
}
