//! What a run measures: its evaluators and the fields that they read.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::spec::{EvaluatorSpec, builtin};
use crate::project::wrong;

/// Which fields the items of a run have.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ItemFields {
    pub(super) context: bool,
    pub(super) ground_truth: bool,
    pub(super) tools: bool,
}

/// The evaluators of a run. Without a choice of the program these are three usual ones, and one more for items with tools.
pub(super) fn choose(chosen: &[EvaluatorSpec], has_tools: bool) -> Vec<EvaluatorSpec> {
    if !chosen.is_empty() {
        return chosen.to_vec();
    }
    let mut names = vec![
        builtin::RELEVANCE,
        builtin::COHERENCE,
        builtin::TASK_ADHERENCE,
    ];
    if has_tools {
        names.push(builtin::TOOL_CALL_ACCURACY);
    }
    names.into_iter().map(Into::into).collect()
}

/// Leaves out what cannot work without tools.
pub(super) fn without_tools(evaluators: Vec<EvaluatorSpec>) -> Result<Vec<EvaluatorSpec>> {
    let (removed, kept): (Vec<_>, Vec<_>) =
        evaluators.into_iter().partition(EvaluatorSpec::needs_tools);
    let names = removed.iter().map(ToString::to_string);
    let names = names.collect::<Vec<_>>().join(", ");
    if kept.is_empty() {
        return Err(wrong(format!(
            "All requested evaluators ({names}) require tool definitions, but no items have tools. Either add tool definitions to \
             your items or choose evaluators that do not require tools."
        )));
    }
    if !removed.is_empty() {
        tracing::info!(
            evaluators = names,
            "evaluators for tools are left out, because no item has tools"
        );
    }
    Ok(kept)
}

/// The field `testing_criteria`. With `fields`, it also says where each evaluator finds its input in an item.
pub(super) fn criteria(
    evaluators: &[EvaluatorSpec],
    model: &str,
    fields: Option<ItemFields>,
) -> Result<Vec<Value>> {
    let criterion = |evaluator: &EvaluatorSpec| {
        let mut out = json!({
            "type": "azure_ai_evaluator",
            "name": evaluator.shown(),
            "evaluator_name": evaluator.service_name()?,
            "initialization_parameters": {"deployment_name": model},
        });
        let mut set = |key: &str, value: Value| {
            if let Value::Object(out) = &mut out {
                out.insert(key.to_owned(), value);
            }
        };
        if let EvaluatorSpec::Rubric(rubric) = evaluator {
            if let Some(version) = &rubric.version {
                set("evaluator_version", version.as_str().into());
            } else {
                tracing::warn!(
                    evaluator = rubric.name,
                    "GeneratedEvaluatorRef '{}' has no pinned version; the run uses the newest one, so two runs can use two versions",
                    rubric.name
                );
            }
        }
        if let Some(fields) = fields {
            set("data_mapping", mapping(evaluator, fields).into());
        }
        Ok(out)
    };
    evaluators.iter().map(criterion).collect()
}

fn mapping(evaluator: &EvaluatorSpec, fields: ItemFields) -> JsonMap {
    let reads_messages = evaluator.reads_messages();
    let (query, response) = if reads_messages {
        ("query_messages", "response_messages")
    } else {
        ("query", "response")
    };
    let mut out = JsonMap::new();
    let mut map = |to: &str, from: &str| {
        // The service puts the field of the item in this place.
        out.insert(to.to_owned(), format!("{{{{item.{from}}}}}").into());
    };
    map("query", query);
    map("response", response);
    if evaluator.is_builtin(builtin::GROUNDEDNESS) {
        map("context", "context");
    }
    if evaluator.is_builtin(builtin::SIMILARITY) {
        map("ground_truth", "ground_truth");
    }
    if fields.tools && reads_messages {
        map("tool_definitions", "tool_definitions");
    }
    out
}

/// The JSON schema of an item.
pub(super) fn item_schema(fields: ItemFields) -> Value {
    let all = [
        ("query", "string", true),
        ("response", "string", true),
        ("query_messages", "array", true),
        ("response_messages", "array", true),
        ("context", "string", fields.context),
        ("ground_truth", "string", fields.ground_truth),
        ("tool_definitions", "array", fields.tools),
    ];
    let used = all.into_iter().filter(|(_, _, is_used)| *is_used);
    let properties: JsonMap = used
        .map(|(name, kind, _)| (name.to_owned(), json!({ "type": kind })))
        .collect();
    json!({"type": "object", "properties": properties, "required": ["query", "response"]})
}
