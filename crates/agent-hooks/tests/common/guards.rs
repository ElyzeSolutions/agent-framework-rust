//! Hooks for the tests, and the records of what they saw.

use std::sync::{Arc, Mutex};

use agent_framework_agent_hooks::sdk::{
    AgentContext, Decision, InterceptionRecord, Interceptor, Transform, Verdict,
};
use async_trait::async_trait;
use serde_json::Value;

/// All events of a run with one tool call.
pub const FULL_TOOL_RUN: [&str; 10] = [
    "agent_startup",
    "input",
    "pre_model_call",
    "post_model_call",
    "pre_tool_call",
    "post_tool_call",
    "pre_model_call",
    "post_model_call",
    "output",
    "agent_shutdown",
];

/// All events of a run without tools.
pub const PLAIN_RUN: [&str; 6] = [
    "agent_startup",
    "input",
    "pre_model_call",
    "post_model_call",
    "output",
    "agent_shutdown",
];

/// Allows everything and remembers each event. All copies are the same hook.
#[derive(Clone, Default)]
pub struct Allow(Arc<Mutex<Vec<Value>>>);

impl Allow {
    /// The events of one point.
    pub fn at(&self, point: &str) -> Vec<Value> {
        let mut events = self.0.lock().unwrap().clone();
        events.retain(|event| event["interception_point"] == point);
        events
    }
}

#[async_trait]
impl Interceptor for Allow {
    async fn intercept(&self, context: &AgentContext) -> Verdict {
        self.0.lock().unwrap().push(Value::Object(context.clone()));
        Verdict::allow()
    }
}

/// Decides about one point and allows everything else.
pub struct Guard<F> {
    point: &'static str,
    decide: F,
}

#[async_trait]
impl<F: Fn(&AgentContext) -> Verdict + Send + Sync> Interceptor for Guard<F> {
    async fn intercept(&self, context: &AgentContext) -> Verdict {
        if context.get("interception_point").and_then(Value::as_str) == Some(self.point) {
            return (self.decide)(context);
        }
        Verdict::allow()
    }
}

/// Decides with this rule at one point.
pub fn guard<F: Fn(&AgentContext) -> Verdict + Send + Sync>(
    point: &'static str,
    decide: F,
) -> Guard<F> {
    Guard { point, decide }
}

/// Says no at one point.
pub fn deny(point: &'static str, reason: &'static str) -> impl Interceptor + 'static {
    guard(point, move |_: &AgentContext| {
        Verdict::deny(Some(reason.to_owned()), None)
    })
}

/// Panics at one point.
pub fn crash(point: &'static str) -> impl Interceptor + 'static {
    guard(point, |_: &AgentContext| panic!("guard crashed"))
}

/// Writes a value at one point.
pub fn change(
    point: &'static str,
    path: &'static str,
    value: impl Into<Value>,
) -> impl Interceptor + 'static {
    let value = value.into();
    guard(point, move |_: &AgentContext| {
        transform(path, value.clone())
    })
}

/// The verdict that writes a value.
pub fn transform(path: &str, value: impl Into<Value>) -> Verdict {
    Verdict {
        decision: Decision::Transform,
        transform: Some(Transform {
            path: path.to_owned(),
            value: value.into(),
        }),
        ..Verdict::allow()
    }
}

/// The records of all sessions, in order. All copies are the same list.
#[derive(Clone, Default)]
pub struct Records(Arc<Mutex<Vec<InterceptionRecord>>>);

impl Records {
    pub fn sink(&self) -> impl Fn(&InterceptionRecord) + Send + Sync + 'static {
        let records = Arc::clone(&self.0);
        move |record| records.lock().unwrap().push(record.clone())
    }

    pub fn all(&self) -> Vec<InterceptionRecord> {
        self.0.lock().unwrap().clone()
    }

    pub fn points(&self) -> Vec<&'static str> {
        points(&self.all())
    }
}

pub fn points(records: &[InterceptionRecord]) -> Vec<&'static str> {
    let points = records.iter();
    points
        .map(|record| record.interception_point.as_str())
        .collect()
}
