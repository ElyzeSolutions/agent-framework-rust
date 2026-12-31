//! The work that the scheduler gives to the host, and the host to the app.
//!
//! The host gives an item out again only when the answer says that something of it is missing. It takes each other problem as the end of
//! the item: the orchestration or the operation failed.

use std::collections::HashMap;

use agent_framework_durable::Runner;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OrchestratorRequest, OrchestratorResponse,
};
use agent_framework_durable::worker::Fault;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use prost::Message;
use prost_types::value::Kind;
use serde_json::Value;

use crate::host::{Invocation, Outcome, fit, mark, restore, unmark};
use crate::manifest::{CONTEXT, INPUT};

pub(super) async fn orchestration(runner: &Runner, call: &Invocation) -> Outcome {
    let Some(mut request) = read::<OrchestratorRequest>(call) else {
        return failed("orchestration");
    };
    let again = OrchestratorResponse {
        instance_id: request.instance_id.clone(),
        requires_history: true,
        ..OrchestratorResponse::default()
    };
    if is_shortened(&request.properties) {
        return write(&again);
    }
    restore(&mut request);
    match runner.orchestration(request).await {
        Ok(mut answer) => {
            mark(&mut answer);
            fit(&mut answer);
            write(&answer)
        }
        Err(Fault::Redeliver) => write(&again),
        Err(Fault::Failed(_)) => failed("orchestration"),
    }
}

pub(super) async fn entity(runner: &Runner, call: &Invocation) -> Outcome {
    let Some(batch) = read::<EntityBatchRequest>(call) else {
        return failed("entity");
    };
    let again = EntityBatchResult {
        requires_state: true,
        ..EntityBatchResult::default()
    };
    if is_shortened(&batch.properties) {
        return write(&again);
    }
    match runner.entity(batch).await {
        Ok(answer) => write(&answer),
        Err(Fault::Redeliver) => write(&again),
        Err(Fault::Failed(_)) => failed("entity"),
    }
}

pub(super) async fn activity(runner: &Runner, name: &str, call: &Invocation) -> Outcome {
    // A step without an input has none in the call.
    let step = call.text(INPUT).ok().map_or_default(unmark);
    let input = step.input;
    let input = input.map(|text| serde_json::from_str(&text).unwrap_or(Value::String(text)));
    let instance = call.instance().unwrap_or_default();
    match runner
        .activity(name, &step.version, &instance, input.unwrap_or_default())
        .await
    {
        Ok(value) => Outcome::Value(value),
        // The host cannot give a step out again. The orchestration sees a failure, and its code can try once more.
        Err(_) => failed("activity"),
    }
}

/// In a longer session of the host the state is only in the first call. The app keeps nothing between two calls, so it asks for the
/// whole item. Without this check, a conversation would start again from nothing.
fn is_shortened(properties: &HashMap<String, prost_types::Value>) -> bool {
    let value = properties.get("IncludeState");
    matches!(
        value.and_then(|value| value.kind.as_ref()),
        Some(Kind::BoolValue(false))
    )
}

fn read<T: Message + Default>(call: &Invocation) -> Option<T> {
    let bytes = STANDARD.decode(call.text(CONTEXT).ok()?).ok()?;
    T::decode(bytes.as_slice()).ok()
}

fn write(answer: &impl Message) -> Outcome {
    Outcome::Value(STANDARD.encode(answer.encode_to_vec()).into())
}

fn failed(kind: &str) -> Outcome {
    tracing::error!(kind, "an item of the scheduler failed");
    Outcome::Failed
}
