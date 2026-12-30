//! Unusual inputs give the same as in Agent Framework for Python. `reference.py` writes the inputs and what Python makes of them.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content,
    CumulativeUsageProjector, Error, ErrorKind, Message, Result, Role, prepend_instructions,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const CASES: &str = include_str!("reference.json");

fn read<T: DeserializeOwned>(value: &Value) -> Result<T> {
    let value = serde_json::from_value(value.clone());
    value.map_err(|error| Error::new(ErrorKind::InvalidValue, error.to_string()))
}

fn write(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

macro_rules! stream {
    ($response:ident, $update:ident, $updates:expr) => {{
        let updates: Vec<$update> = read($updates)?;
        let response = $response::from_updates(updates)?;
        let again = $response::from_updates(response.to_updates())?;
        let (again, first) = (write(&again), write(&response));
        let again = (again != first).then_some(again);
        json!({
            "response": response,
            "properties": response.additional_properties,
            "text": response.text(),
            "unmeasured": response.unmeasured_usage_counts,
            "state": response.operation_state,
            "updates": response.to_updates(),
            "again": again,
            "value": response.parse::<Value>().unwrap_or_else(|_| Some(json!("not JSON"))),
        })
    }};
}

#[derive(Deserialize)]
struct Prepend {
    messages: Vec<Message>,
    instructions: Vec<String>,
}

fn run(case: &Value) -> Result<Value> {
    if let Some(updates) = case.get("updates") {
        return Ok(if case.get("agent") == Some(&json!(true)) {
            stream!(AgentResponse, AgentResponseUpdate, updates)
        } else {
            stream!(ChatResponse, ChatResponseUpdate, updates)
        });
    }
    if let Some(parts) = case.get("parts") {
        let mut parts = read::<Vec<Content>>(parts)?.into_iter();
        let mut first = parts.next().unwrap();
        parts.try_for_each(|part| first.join(part))?;
        return Ok(write(first));
    }
    if let Some(steps) = case.get("project") {
        let mut projector = CumulativeUsageProjector::new();
        let mut seen = Vec::new();
        for step in read::<Vec<Option<Vec<Content>>>>(steps)? {
            if let Some(mut contents) = step {
                projector.project(&mut contents);
                seen.push(contents);
            } else {
                projector.complete_inner_stream();
            }
        }
        return Ok(write(seen));
    }
    let case: Prepend = read(case)?;
    let done = prepend_instructions(case.messages, case.instructions, &Role::SYSTEM);
    Ok(write(done))
}

fn error_name(error: &Error) -> &'static str {
    match error.kind() {
        ErrorKind::AdditionMismatch => "AdditionItemMismatch",
        ErrorKind::Content => "ContentError",
        ErrorKind::InvalidType => "TypeError",
        ErrorKind::InvalidValue => "ValueError",
        _ => "another error",
    }
}

#[test]
fn unusual_inputs_give_the_same_as_in_python() {
    let cases: serde_json::Map<String, Value> = serde_json::from_str(CASES).unwrap();
    let mut different = Vec::new();
    for (name, case) in &cases {
        let expected = &case["python"];
        let found = run(case).unwrap_or_else(|error| json!({"error": error_name(&error)}));
        if found != *expected {
            different.push(format!("{name}\n  Python: {expected}\n  Rust:   {found}"));
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n"));
}
