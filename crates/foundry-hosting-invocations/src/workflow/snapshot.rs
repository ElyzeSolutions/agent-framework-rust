//! The saved frames of a turn. A second request with the same call id gets them again.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use super::held::Frames;
use crate::failure::Failure;

const OUTPUT: &str = "output";
/// The frames before the first question were too large. The name is the same as in Python.
const OMITTED: &str = "output_omitted";

/// `held` are the frames from the first question on.
pub(super) fn pack(stored: Frames, held: &[Value]) -> JsonMap {
    match stored.finish() {
        Some(frames) => JsonMap::from_iter([(OUTPUT.to_owned(), frames.into())]),
        None => JsonMap::from_iter([
            (OUTPUT.to_owned(), held.into()),
            (OMITTED.to_owned(), true.into()),
        ]),
    }
}

/// # Errors
///
/// The answer was too large to be kept, or somebody changed it.
pub(super) fn unpack(snapshot: Option<&JsonMap>) -> Result<Vec<Value>, Failure> {
    let damaged = || {
        tracing::error!("The stored Invocations workflow output snapshot is invalid.");
        Failure::workflow()
    };
    let snapshot = snapshot.ok_or_else(damaged)?;
    let frames = snapshot.get(OUTPUT).and_then(Value::as_array);
    let frames = frames.filter(|frames| frames.iter().all(is_frame));
    let frames = frames.ok_or_else(damaged)?;
    if frames.is_empty() && snapshot.contains_key(OMITTED) {
        return Err(Failure::no_replay());
    }
    Ok(frames.clone())
}

fn is_frame(frame: &Value) -> bool {
    let Some(frame) = frame.as_object() else {
        return false;
    };
    let names: &[&str] = match frame.get("type").and_then(Value::as_str) {
        Some("output") => &["type", "data", "executor_id"],
        Some("request_info") => &["type", "data", "request_id", "source_executor_id"],
        _ => return false,
    };
    frame.len() == names.len() && names.iter().all(|name| frame.contains_key(*name))
}
