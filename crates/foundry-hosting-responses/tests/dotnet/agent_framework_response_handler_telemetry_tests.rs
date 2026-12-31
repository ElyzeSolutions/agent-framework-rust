//! `AgentFrameworkResponseHandlerTelemetryTests.cs`: the spans of a hosted agent. The agent makes them itself.

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::{Agent, AgentInfo, AgentSetup, AgentStream, RunRequest};
use agent_framework_testkit::{FakeClient, Recorder, SpanRecord, say};

use crate::support::models::shared;
use crate::support::{Caller, host_of};

const NAME: &str = "TelemetryTestAgent";

/// An agent of the program around another one. It gives the switches of the test to each run.
struct Measured(ChatAgent, Telemetry);

impl Agent for Measured {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.0.setup()
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        request.values = request.values.with(self.1.clone());
        self.0.respond(request)
    }
}

/// Asks a host so many times and gives the spans of the runs of its agent.
async fn runs(requests: usize) -> Vec<SpanRecord> {
    let recording = Recorder::start();
    let client = FakeClient::new((0..requests).map(|_| say("hello")));
    let agent = ChatAgent::builder(client).name(NAME).build().unwrap();
    let telemetry = recording.telemetry(&[]).unwrap();
    let caller = Caller::local(host_of(shared(Measured(agent, telemetry))));
    for is_stream in [false, true].into_iter().cycle().take(requests) {
        caller.say("Hello", is_stream).await.complete();
    }
    let spans = recording.spans().into_iter();
    let is_run = |span: &SpanRecord| span.get(names::AGENT_NAME).as_deref() == Some(NAME);
    spans.filter(is_run).collect()
}

fn operations(spans: &[SpanRecord]) -> Vec<String> {
    let spans = spans.iter();
    spans
        .filter_map(|span| span.get(names::OPERATION))
        .collect()
}

#[tokio::test]
async fn create_async_default_agent_emits_invoke_agent_span_async() {
    let spans = runs(1).await;
    assert_eq!(operations(&spans), ["invoke_agent"]);
    assert!(spans[0].get(names::AGENT_ID).is_some());
    assert!(spans[0].is_closed && !spans[0].is_error());
}

#[tokio::test]
async fn create_async_singleton_factory_agent_emits_invoke_agent_span_async() {
    assert_eq!(operations(&runs(2).await), ["invoke_agent"; 2]);
}

/// The agent around the measured one adds no span.
#[tokio::test]
async fn create_async_already_instrumented_agent_emits_single_span_per_run_async() {
    let spans = runs(2).await;
    assert_eq!(spans.len(), 2);
    assert!(!spans[1].is_in(&spans[0]));
}

#[tokio::test]
async fn create_async_default_agent_span_display_name_contains_agent_name_async() {
    let spans = runs(1).await;
    assert_eq!(spans[0].name, format!("invoke_agent {NAME}"));
}
