//! Results for calls that an earlier run made.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use super::{call_id_of, calls_of};
use crate::json::is_filled;
use crate::messages::{MCP_RESULT, protocol_role};

/// Puts each result behind the message that made its call. A result without such a message comes back.
///
/// An id can come again in a later turn. The result then belongs to the newest call without an answer.
/// The old answers to an approval go away, because the results take their place.
pub(crate) fn place_results(messages: &mut Vec<JsonMap>, results: Vec<JsonMap>) -> Vec<JsonMap> {
    messages.retain(|message| !message.get("function_approvals").is_some_and(is_filled));
    let mut waiting: HashMap<String, Vec<JsonMap>> = HashMap::new();
    let mut order = Vec::new();
    let mut rest = Vec::new();
    for result in results {
        let Some(id) = call_id_of(&result) else {
            rest.push(result);
            continue;
        };
        let list = waiting.entry(id.clone()).or_default();
        if list.is_empty() {
            order.push(id);
        }
        list.push(result);
    }
    if waiting.is_empty() {
        return rest;
    }

    let places = places(messages, &waiting);
    let mut removed = HashSet::new();
    let mut added: HashMap<usize, Vec<JsonMap>> = HashMap::new();
    for id in order {
        let mut results = waiting.remove(&id).unwrap_or_default();
        let Some(place) = places.get(&id) else {
            rest.extend(results);
            continue;
        };
        for answer in &place.answers {
            let is_marked = |message: &JsonMap| message.get(MCP_RESULT) == Some(&Value::Bool(true));
            let has_mark = messages.get(*answer).is_some_and(is_marked);
            // The stored answer has the part for the screen, and the new one lost it.
            if has_mark && results.first().is_some_and(|result| !is_marked(result)) {
                results.remove(0);
            } else {
                removed.insert(*answer);
            }
        }
        added.entry(place.call).or_default().extend(results);
    }
    let old = std::mem::take(messages);
    for (index, message) in old.into_iter().enumerate() {
        if !removed.contains(&index) {
            messages.push(message);
        }
        messages.extend(added.remove(&index).unwrap_or_default());
    }
    rest
}

/// Where a call is, and where its answers are.
struct Place {
    call: usize,
    answers: Vec<usize>,
}

fn places(messages: &[JsonMap], wanted: &HashMap<String, Vec<JsonMap>>) -> HashMap<String, Place> {
    let mut places: HashMap<String, Place> = HashMap::new();
    let mut without_answer: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        match protocol_role(message.get("role")) {
            "assistant" => {
                for id in calls_of(message).filter(|id| wanted.contains_key(id)) {
                    let place = Place {
                        call: index,
                        answers: Vec::new(),
                    };
                    without_answer.entry(id.clone()).or_default().push(index);
                    places.insert(id, place);
                }
            }
            "tool" => {
                let Some(id) = call_id_of(message) else {
                    continue;
                };
                if let Some(place) = places.get_mut(&id) {
                    place.answers.push(index);
                }
                if let Some(calls) = without_answer.get_mut(&id) {
                    calls.pop();
                }
            }
            _ => {}
        }
    }
    for (id, calls) in without_answer {
        let Some(call) = calls.last().copied() else {
            continue;
        };
        let place = Place {
            call,
            answers: Vec::new(),
        };
        places.insert(id, place);
    }
    places
}
