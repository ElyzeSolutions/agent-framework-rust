//! The answer in the saved state of a workflow. After a restart it is there again, together with the checkpoint of the same moment.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use crate::answer::Answer;
use crate::clean::PRIVATE;

/// The answer was too large to be kept. The name is the same as in Python.
const OMITTED: &str = "output_omitted";
/// The notes of the server are only for one place, so the state of the workflow has no copy.
const OF_SERVER: &str = "_host_";

pub(super) fn is_of_server(name: &str) -> bool {
    name.starts_with(OF_SERVER)
}

/// The answer now, or only its notes when it is larger than `most` bytes.
pub(super) fn take(answer: &Answer, most: usize) -> Result<JsonMap> {
    let mut snapshot = answer.stored();
    if let Some(Value::Object(notes)) = snapshot.get_mut(PRIVATE) {
        notes.retain(|name, _| !is_of_server(name));
    }
    let size = serde_json::to_vec(&snapshot)?.len();
    if size > most {
        snapshot.retain(|name, _| name == "id" || name == PRIVATE);
        snapshot.insert(OMITTED.to_owned(), Value::Bool(true));
    }
    Ok(snapshot)
}

pub(super) fn is_omitted(snapshot: Option<&JsonMap>) -> bool {
    snapshot.and_then(|snapshot| snapshot.get(OMITTED)) == Some(&Value::Bool(true))
}
