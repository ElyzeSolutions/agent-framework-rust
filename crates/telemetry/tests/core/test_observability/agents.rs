//! The span of a run of an agent.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{AgentResponse, Message, Result, UsageDetails};
use agent_framework_core::{AgentExt as _, AgentStream, ChatClient as _, ChatRequest, Session};
use agent_framework_telemetry::{ObservedClient, TelemetryConversation};
use agent_framework_testkit::{Recorder, SpanRecord};
use futures_util::StreamExt as _;

use super::small_agent::{SmallAgent, parts};
use super::{Probe, SENSITIVE};

/// The only span, which is the one of the run.
pub fn only_span(probe: &Probe) -> SpanRecord {
    let mut spans = probe.recording.spans();
    assert_eq!(spans.len(), 1);
    let span = spans.remove(0);
    assert!(span.is_closed);
    span
}

/// Runs with a stream: the updates, and then the whole answer.
pub async fn read(mut stream: AgentStream) -> (Vec<String>, Result<AgentResponse>) {
    let mut texts = Vec::new();
    while let Some(Ok(update)) = stream.next().await {
        texts.push(update.text());
    }
    (texts, stream.finish().await)
}

fn says_who(span: &SpanRecord) {
    assert_eq!(span.name, "invoke_agent test_agent");
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::OPERATION), "invoke_agent");
    assert_eq!(get(names::PROVIDER_NAME), "test_agent_system");
    assert_eq!(get(names::AGENT_ID), "test_agent_id");
    assert_eq!(get(names::AGENT_NAME), "test_agent");
    assert_eq!(get(names::AGENT_DESCRIPTION), "Test agent description");
    assert_eq!(get(names::REQUEST_MODEL), "TestModel");
}

#[tokio::test]
async fn test_agent_telemetry_conversation_override_is_scoped() {
    let probe = Probe::new(&[]);
    let agent = SmallAgent::new();
    let session = Session::new();
    session.set_service_id(Some("provider-conversation".into()));
    let run = |text| {
        agent
            .run(text)
            .session(&session)
            .value(probe.telemetry.clone())
    };
    let own = TelemetryConversation::new("application-thread");
    run("First turn").value(own).await.unwrap();
    run("Second turn").await.unwrap();
    let ids: Vec<_> = probe
        .recording
        .spans()
        .iter()
        .map(|span| span.get(names::CONVERSATION_ID))
        .collect();
    let ids: Vec<_> = ids.iter().map(|id| id.as_deref().unwrap()).collect();
    assert_eq!(ids, ["application-thread", "provider-conversation"]);
}

#[tokio::test]
async fn test_agent_span_captures_response_telemetry_without_inner_chat_span() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let agent = SmallAgent::new();
        agent
            .run("Test message")
            .value(probe.telemetry.clone())
            .await
            .unwrap();
        let span = only_span(&probe);
        says_who(&span);
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::RESPONSE_ID), "test_response_id");
        assert_eq!(get(names::INPUT_TOKENS), "15");
        assert_eq!(get(names::OUTPUT_TOKENS), "25");
        assert_eq!(span.get(names::OUTPUT_MESSAGES).is_some(), is_sensitive);
    }
}

#[tokio::test]
async fn test_agent_streaming_response_with_diagnostics_enabled() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let agent = SmallAgent::new();
        let stream = agent
            .run("Test message")
            .value(probe.telemetry.clone())
            .stream();
        let (texts, answer) = read(stream).await;
        answer.unwrap();
        assert_eq!(texts.len(), 2);
        let span = only_span(&probe);
        says_who(&span);
        assert_eq!(span.get(names::OUTPUT_MESSAGES).is_some(), is_sensitive);
    }
}

#[tokio::test]
async fn test_agent_streaming_sync_setup_span_is_parented_to_agent_span() {
    let probe = Probe::new(&[]);
    let agent = SmallAgent::with(|_| {
        let _setup = tracing::info_span!("agent_subclass_sync_setup").entered();
        parts(["hi"], None)
    });
    let stream = agent.run("go").value(probe.telemetry.clone()).stream();
    read(stream).await.1.unwrap();
    let run = probe.recording.span("invoke_agent");
    let setup = probe.recording.span("agent_subclass_sync_setup");
    assert!(run.is_first());
    assert!(setup.is_in(&run));
}

#[tokio::test]
async fn test_agent_observability() {
    for switches in [SENSITIVE, &[]] {
        let probe = Probe::new(switches);
        let agent = SmallAgent::new();
        agent
            .run("Hello")
            .value(probe.telemetry.clone())
            .await
            .unwrap();
        only_span(&probe);
        // The events are the ones of the requests to a model.
        assert_eq!(probe.recording.messages(), []);
    }
}

#[tokio::test]
async fn test_agent_streaming_observability() {
    for switches in [SENSITIVE, &[]] {
        let probe = Probe::new(switches);
        let agent = SmallAgent::with(|_| parts(["Hello ", "World"], None));
        let stream = agent.run("Hello").value(probe.telemetry.clone()).stream();
        let (texts, answer) = read(stream).await;
        assert_eq!(texts.len(), 2);
        assert_eq!(answer.unwrap().text(), "Hello World");
        only_span(&probe);
    }
}

#[tokio::test]
async fn test_agent_when_disabled() {
    let probe = Probe::new(&[("ENABLE_INSTRUMENTATION", "false")]);
    let agent = SmallAgent::new();
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    assert_eq!(probe.recording.names(), <[&str; 0]>::default());
}

#[tokio::test]
async fn test_agent_streaming_when_disabled() {
    let probe = Probe::new(&[("ENABLE_INSTRUMENTATION", "false")]);
    let agent = SmallAgent::with(|_| parts(["test"], None));
    let stream = agent.run("Hello").value(probe.telemetry.clone()).stream();
    assert_eq!(read(stream).await.0, ["test"]);
    assert_eq!(probe.recording.names(), <[&str; 0]>::default());
}

#[tokio::test]
async fn test_get_span_attributes_with_agent_info() {
    let probe = Probe::new(&[]);
    let agent = SmallAgent::new();
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    says_who(&only_span(&probe));
}

/// Nobody records the span, so nobody pays for the JSON of the messages. The run itself is as before.
async fn no_messages_without_a_reader(run: impl AsyncFn(&SmallAgent, &Probe)) {
    let probe = Probe::of(Recorder::start_without_spans(), SENSITIVE);
    run(&SmallAgent::new(), &probe).await;
    let told = probe.recording.everything();
    assert!(!told.contains("Test message"), "{told}");
    assert!(!told.contains("agent"), "{told}");
}

#[tokio::test]
async fn test_agent_capture_messages_skipped_when_span_not_recording() {
    no_messages_without_a_reader(async |agent, probe| {
        let run = agent.run("Test message").value(probe.telemetry.clone());
        assert_eq!(run.await.unwrap().text(), "Agent response");
    })
    .await;
}

#[tokio::test]
async fn test_agent_streaming_capture_messages_skipped_when_span_not_recording() {
    no_messages_without_a_reader(async |agent, probe| {
        let run = agent.run("Test message").value(probe.telemetry.clone());
        assert_eq!(read(run.stream()).await.0.len(), 2);
    })
    .await;
}

/// Starts here, and reads in another task.
#[tokio::test]
async fn test_agent_streaming_contextvars_safe_when_consumed_in_different_context() {
    let probe = Probe::new(SENSITIVE);
    let stream: AgentStream = SmallAgent::new()
        .run("Hello")
        .value(probe.telemetry.clone())
        .stream();
    let (texts, answer) = tokio::spawn(read(stream)).await.unwrap();
    answer.unwrap();
    assert_eq!(texts.len(), 2);
    assert!(!only_span(&probe).is_error());
}

#[tokio::test]
async fn test_agent_run_contextvars_safe_when_awaited_in_different_context() {
    let probe = Probe::new(SENSITIVE);
    let run = SmallAgent::new()
        .run("Hello")
        .value(probe.telemetry.clone())
        .into_future();
    tokio::spawn(run).await.unwrap().unwrap();
    assert!(!only_span(&probe).is_error());
}

/// An agent that asks a model and makes its own answer of it, with other numbers and another id.
async fn with_a_model() -> SpanRecord {
    let probe = Probe::new(&[]);
    let mut response = super::test_response();
    response.response_id = Some("resp_of_the_model".to_owned());
    let model = ObservedClient::new(super::client(response));
    let agent = SmallAgent::with(move |request| {
        let mut call = ChatRequest::new(request.input.clone(), super::test_model());
        call.call.values = request.values.clone();
        let answer = model.respond(call);
        AgentStream::generate(|_| async move {
            answer.finish().await?;
            let usage = UsageDetails::new()
                .with(UsageDetails::INPUT, 100)
                .with(UsageDetails::OUTPUT, 50)
                .with(UsageDetails::REASONING, 30);
            let mut answer = AgentResponse::new(vec![Message::assistant("done")]);
            answer.usage_details = Some(usage);
            answer.response_id = Some("resp_123".to_owned());
            Ok(answer)
        })
    });
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    let run = probe.recording.span("invoke_agent");
    assert!(probe.recording.span("chat").is_in(&run));
    run
}

/// The tokens of the requests count, not the ones that the agent tells.
#[tokio::test]
async fn test_get_response_attributes_capture_usage_false() {
    let span = with_a_model().await;
    assert_eq!(span.get(names::INPUT_TOKENS).as_deref(), Some("10"));
    assert_eq!(span.get(names::OUTPUT_TOKENS).as_deref(), Some("20"));
    assert_eq!(span.get(names::REASONING_TOKENS), None);
}

/// The span of the request has the id already.
#[tokio::test]
async fn test_get_response_attributes_capture_response_id_false() {
    let span = with_a_model().await;
    assert_eq!(span.get(names::RESPONSE_ID), None);
}
