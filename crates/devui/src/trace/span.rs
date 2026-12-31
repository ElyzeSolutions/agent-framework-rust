//! One span in the form of the screen.

use std::fmt::Debug;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use uuid::Uuid;

use super::Queue;
use crate::json::Json as _;

/// The most events that a span keeps.
const MOST_EVENTS: usize = 200;

/// The values of a span.
#[derive(Default)]
pub(super) struct Fields(JsonMap);

/// A span that did not end yet.
pub(super) struct OpenSpan {
    pub queue: Arc<Queue>,
    pub id: u64,
    pub fields: Fields,
    parent: Option<u64>,
    name: &'static str,
    began: SystemTime,
    events: Vec<Value>,
}

fn seconds(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0.0, |time| time.as_secs_f64())
}

impl OpenSpan {
    pub(super) fn new(
        queue: Arc<Queue>,
        parent: Option<u64>,
        name: &'static str,
        fields: Fields,
    ) -> Self {
        Self {
            queue,
            id: Uuid::new_v4().as_u64_pair().0,
            fields,
            parent,
            name,
            began: SystemTime::now(),
            events: Vec::new(),
        }
    }

    pub(super) fn add_event(&mut self, name: &str, fields: Fields) {
        if self.events.len() < MOST_EVENTS {
            let mut fields = fields.0;
            // An event of a span tells its name in the message.
            let name = fields.remove("message").unwrap_or_else(|| name.into());
            let time = seconds(SystemTime::now());
            self.events
                .push(json!({ "name": name, "timestamp": time, "attributes": fields }));
        }
    }

    pub(super) fn finish(self) -> Value {
        let ended = SystemTime::now();
        let duration = ended.duration_since(self.began).unwrap_or_default();
        let mut fields = self.fields.0;
        let mut own = |name: &str| {
            fields
                .remove(name)
                .and_then(|value| value.as_str().map(str::to_owned))
        };
        let name = own("otel.name");
        let status = own("otel.status_code").unwrap_or_else(|| "UNSET".to_owned());
        let failure = own("otel.status_description");
        own("otel.kind");
        let hex = |id: u64| format!("{id:016x}");
        let mut span = json!({
            "type": "trace_span",
            "span_id": hex(self.id),
            "trace_id": format!("{:032x}", self.queue.trace_id),
            "parent_span_id": self.parent.map(hex),
            "operation_name": name.unwrap_or_else(|| self.name.to_owned()),
            "start_time": seconds(self.began),
            "end_time": seconds(ended),
            "duration_ms": duration.as_secs_f64() * 1000.0,
            "attributes": fields,
            // The two forms that the screen shows in green are this one and `OK`.
            "status": if status == "UNSET" { "StatusCode.UNSET" } else { &status },
            "response_id": self.queue.response_id,
            "entity_id": self.queue.entity_id,
        });
        if !self.events.is_empty() {
            span.set("events", self.events.into());
        }
        if status == "ERROR" {
            span.set(
                "error",
                failure.unwrap_or_else(|| "Unknown error".to_owned()).into(),
            );
        }
        span
    }
}

impl Fields {
    fn put(&mut self, field: &Field, value: impl Into<Value>) {
        self.0.insert(field.name().to_owned(), value.into());
    }
}

impl Visit for Fields {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, value);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value);
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.put(field, format!("{value:?}"));
    }
}
