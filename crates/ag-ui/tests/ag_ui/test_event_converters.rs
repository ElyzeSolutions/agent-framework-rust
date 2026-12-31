//! `AGUIEventConverter`, and the answer that its updates make.

mod test_agui_event_converter;

use agent_framework_ag_ui::{EventConverter, join_updates};
use agent_framework_core::types::{AgentResponse, ChatResponse, ChatResponseUpdate, Raw};
use serde::Deserialize;

use crate::logs::logs_of;
use crate::support::*;

fn convert(converter: &mut EventConverter, event: &Value) -> Value {
    as_json(converter.convert(&object(event)))
}

fn convert_all(converter: &mut EventConverter, events: &Value) -> Vec<Value> {
    items(events)
        .map(|event| convert(converter, event))
        .collect()
}

fn in_run_456() -> EventConverter {
    EventConverter {
        thread_id: Some("thread_123".to_owned()),
        run_id: Some("run_456".to_owned()),
        ..EventConverter::default()
    }
}

/// The arguments that the updates of a call give together.
fn all_arguments(updates: &[Value]) -> String {
    let parts = updates
        .iter()
        .map(|update| &update["contents"][0]["arguments"]);
    parts.map(text).collect()
}

fn updates_of(events: &Value) -> Vec<ChatResponseUpdate> {
    let mut converter = EventConverter::default();
    items(events)
        .filter_map(|event| converter.convert(&object(event)))
        .collect()
}
