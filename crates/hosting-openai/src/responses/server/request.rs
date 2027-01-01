//! Reads what a request wants from the server.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{AgentState, Agents, HostError, HostResult};
use serde_json::{Value, json};

use crate::AllowedOptions;
use crate::items::input_items;
use crate::page::metadata;
use crate::responses::{Continuation, ResponsesRun, request, responses_session_id};

/// Who answers.
#[derive(Debug, Clone)]
pub(super) enum Choice {
    /// This agent, whatever the request says.
    Only(AgentState),
    /// The one that the request names.
    Named(Agents),
}

/// A request that has no mistake.
#[derive(Debug)]
pub(super) struct Request {
    pub(super) agent: AgentState,
    pub(super) run: ResponsesRun,
    pub(super) after: Option<Continuation>,
    pub(super) in_background: bool,
    pub(super) keeps: bool,
    pub(super) model: Option<String>,
    pub(super) input: Vec<Value>,
    /// The fields that each form of the answer repeats.
    pub(super) echo: JsonMap,
}

impl Request {
    pub(super) fn read(
        body: &JsonMap,
        choice: &Choice,
        allowed: &AllowedOptions,
    ) -> HostResult<Self> {
        let after = responses_session_id(body)?;
        // The kept input and the conversation must not have more than the run.
        let input = allowed.messages_in(body, "input");
        let run = request::read(body, &input, allowed)?;
        let notes = metadata(body)?;
        let in_background = flag(body, "background")?.unwrap_or(false);
        let keeps = flag(body, "store")?.unwrap_or(true);
        if in_background && !keeps {
            let text = "Background answers need `store` to be true.";
            return Err(HostError::invalid(text).with_param("background"));
        }
        let named = name_of(body, &notes);
        let agent = find(choice, named.as_deref())?;
        let model = body.get("model").and_then(Value::as_str);
        let model = model.filter(|model| !model.is_empty()).map(str::to_owned);
        let mut echo = echo(body, allowed);
        echo.insert("background".to_owned(), json!(in_background));
        echo.insert("store".to_owned(), json!(keeps));
        echo.insert("metadata".to_owned(), Value::Object(notes));
        let previous = match &after {
            Some(Continuation::Response(id)) => json!(id),
            _ => Value::Null,
        };
        echo.insert("previous_response_id".to_owned(), previous);
        if body.get("agent").is_some_and(|agent| !agent.is_null()) {
            let agent = json!({"type": "agent_id", "name": agent.name()});
            echo.insert("agent".to_owned(), agent);
        }
        Ok(Self {
            agent,
            run,
            after,
            in_background,
            keeps,
            model,
            input: input_items(&input),
            echo,
        })
    }
}

fn flag(body: &JsonMap, name: &'static str) -> HostResult<Option<bool>> {
    match body.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => {
            Err(HostError::invalid(format!("`{name}` must be true or false")).with_param(name))
        }
    }
}

/// The agent that the request names: `agent` as a name or as an object with one, or the note `entity_id`.
fn name_of(body: &JsonMap, notes: &JsonMap) -> Option<String> {
    let agent = body.get("agent");
    let agent = agent.and_then(|agent| agent.get("name").unwrap_or(agent).as_str());
    let noted = || notes.get("entity_id").and_then(Value::as_str);
    let name = agent.filter(|name| !name.is_empty()).or_else(noted);
    name.filter(|name| !name.is_empty()).map(str::to_owned)
}

fn find(choice: &Choice, name: Option<&str>) -> HostResult<AgentState> {
    let agents = match choice {
        Choice::Only(agent) => return Ok(agent.clone()),
        Choice::Named(agents) => agents,
    };
    let name = name.ok_or_else(|| {
        HostError::invalid("No 'agent.name' or 'metadata[\"entity_id\"]' specified in the request.")
            .with_code("missing_required_parameter")
            .with_param("agent")
    })?;
    let found = agents.get(name).cloned();
    found.ok_or_else(|| {
        HostError::invalid(format!("Agent '{name}' not found."))
            .with_code("agent_not_found")
            .with_param("agent")
    })
}

/// The fields of an answer that repeat the settings of the run. A setting that did not reach the run has its usual value, so the
/// caller sees it.
fn echo(body: &JsonMap, allowed: &AllowedOptions) -> JsonMap {
    let usual = json!({
        "error": null,
        "incomplete_details": null,
        "instructions": null,
        "max_output_tokens": null,
        "parallel_tool_calls": true,
        "temperature": null,
        "text": {"format": {"type": "text"}},
        "tool_choice": "auto",
        "tools": [],
        "top_p": null,
        "truncation": "disabled",
        "usage": null,
    });
    let Value::Object(mut echo) = usual else {
        return JsonMap::new();
    };
    for (field, option) in [
        ("instructions", "instructions"),
        ("max_output_tokens", "max_tokens"),
        ("max_tool_calls", "max_tool_calls"),
        ("parallel_tool_calls", "allow_multiple_tool_calls"),
        ("prompt_cache_key", "prompt_cache_key"),
        ("reasoning", "reasoning"),
        ("safety_identifier", "safety_identifier"),
        ("service_tier", "service_tier"),
        ("temperature", "temperature"),
        ("text", "text"),
        ("tool_choice", "tool_choice"),
        ("tools", "tools"),
        ("top_logprobs", "top_logprobs"),
        ("top_p", "top_p"),
        ("truncation", "truncation"),
        ("user", "user"),
    ] {
        let given = body.get(field).filter(|value| !value.is_null());
        if let Some(value) = given.and_then(|value| allowed.shown(option, value)) {
            echo.insert(field.to_owned(), value);
        }
    }
    echo
}
