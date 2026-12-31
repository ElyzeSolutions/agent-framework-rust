//! `test_observability.py`: an agent with its model and its tools.

mod instructions;
mod nesting;
mod tokens;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{ChatResponse, UsageDetails};
use agent_framework_core::{Tool, types::Content};
use agent_framework_testkit::{FakeClient, Recorder, Recording, SpanRecord, answer, tool};

/// Telemetry that a test reads.
struct Probe {
    recording: Recording,
    telemetry: Telemetry,
}

impl Probe {
    fn new(is_sensitive: bool) -> Self {
        let recording = Recorder::start();
        let switch = if is_sensitive { "true" } else { "false" };
        let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", switch)]);
        Self {
            telemetry: telemetry.unwrap(),
            recording,
        }
    }

    /// The spans of one kind, in the order of their start.
    fn spans(&self, operation: &str) -> Vec<SpanRecord> {
        let mut spans = self.recording.spans();
        assert!(spans.iter().all(|span| span.is_closed));
        spans.retain(|span| span.get(names::OPERATION).as_deref() == Some(operation));
        spans
    }

    /// The only span of a run.
    fn run(&self) -> SpanRecord {
        let mut runs = self.spans("invoke_agent");
        assert_eq!(runs.len(), 1);
        runs.remove(0)
    }
}

fn agent(client: &FakeClient) -> ChatAgentBuilder {
    ChatAgent::builder(client.clone())
        .id("test_agent_id")
        .name("test_agent")
}

fn weather() -> Tool {
    tool("get_weather", &["location"], |_| "Sunny, 72°F".to_owned())
}

/// The model wants to call tools.
fn wants(calls: &[(&str, &str, &str)]) -> ChatResponse {
    let calls = calls.iter();
    answer(
        calls
            .map(|(id, name, arguments)| Content::function_call(*id, *name, *arguments))
            .collect(),
    )
}

fn wants_weather() -> ChatResponse {
    wants(&[("call_123", "get_weather", r#"{"location": "Seattle"}"#)])
}

/// The same answer with these tokens.
fn costs(response: ChatResponse, input: i64, output: i64) -> ChatResponse {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output);
    ChatResponse {
        usage_details: Some(usage),
        ..response
    }
}
