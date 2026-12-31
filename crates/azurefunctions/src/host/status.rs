//! The status of a workflow, in the size that the host takes.
//!
//! The host ends a run as failed when its status has more than 16 KB in UTF-16. A person or a model can write such a question, so the app
//! makes the status shorter. The run itself keeps the whole question.

use agent_framework_core::types::JsonMap;
use agent_framework_durable::durabletask::wire::OrchestratorResponse;
use serde_json::{Value, json};

/// In units of UTF-16, with some room to the 8192 of the host.
const MOST: usize = 8_000;
const REQUESTS: &str = "pending_requests";
const INSIDE: &str = "subworkflows";

/// Makes the status fit. First the largest questions lose their content, and a note says so. When there are too many questions or inner
/// workflows, the last ones stay away until others are done: a run writes its status again after each change.
pub(crate) fn fit(answer: &mut OrchestratorResponse) {
    let Some(text) = &mut answer.custom_status else {
        return;
    };
    let mut over = units(text).saturating_sub(MOST);
    if over == 0 {
        return;
    }
    let Ok(Value::Object(mut status)) = serde_json::from_str(text) else {
        return;
    };
    if let Some(Value::Array(requests)) = status.get_mut(REQUESTS) {
        hide_largest(requests, &mut over);
        while over > 0
            && let Some(last) = requests.pop()
        {
            over = over.saturating_sub(size(&last) + 1);
        }
    }
    if let Some(Value::Object(inside)) = status.get_mut(INSIDE) {
        for runs in inside.values_mut().filter_map(Value::as_object_mut) {
            drop_last(runs, &mut over);
        }
    }
    tracing::debug!("the status of a workflow was too large for the host");
    *text = Value::Object(status).to_string();
}

fn hide_largest(requests: &mut [Value], over: &mut usize) {
    let note = json!({"note": "The question is too large for the status of a run in this host."});
    let least = size(&note);
    let values = requests
        .iter_mut()
        .filter_map(|request| request.pointer_mut("/data/value"));
    let mut values: Vec<(usize, &mut Value)> = values.map(|value| (size(value), value)).collect();
    values.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    for (size, value) in values {
        if *over == 0 || size <= least {
            return;
        }
        *over = over.saturating_sub(size - least);
        value.clone_from(&note);
    }
}

fn drop_last(runs: &mut JsonMap, over: &mut usize) {
    while *over > 0
        && let Some(last) = runs.keys().next_back().cloned()
    {
        let run = runs.remove(&last).unwrap_or_default();
        // With two quotes, a colon and a comma.
        *over = over.saturating_sub(units(&last) + size(&run) + 4);
    }
}

fn size(value: &Value) -> usize {
    units(&value.to_string())
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests;
