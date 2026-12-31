//! The span of a request.

use agent_framework_core::telemetry::{Enable, names};
use agent_framework_core::{ChatOptions, ClientInfo, Values};
use agent_framework_telemetry::TelemetryConversation;
use agent_framework_testkit::Recorder;
use serde_json::json;

use super::{BASELINE, Probe, SENSITIVE, model, run, test_model};

#[tokio::test]
async fn test_chat_telemetry_conversation_override_is_scoped_and_telemetry_only() {
    for is_streamed in [false, true] {
        let probe = Probe::new(&[]);
        let client = model();
        let mut options = ChatOptions {
            conversation_id: Some("provider-conversation".to_owned()),
            ..test_model()
        };
        options
            .additional_properties
            .insert("sentinel".to_owned(), json!("unchanged"));
        for conversation in [Some("application-thread"), None] {
            probe.recording.clear();
            let mut request = probe.request(options.clone(), is_streamed);
            if let Some(id) = conversation {
                let values: Values = std::mem::take(&mut request.call.values);
                request.call.values = values.with(TelemetryConversation::new(id));
            }
            run(client.clone(), request).await.unwrap();
            let span = probe.chat();
            assert_eq!(span.get(names::CONVERSATION_ID).as_deref(), conversation);
        }
        for request in client.requests() {
            let sent = &request.options;
            assert_eq!(sent.conversation_id, options.conversation_id);
            assert_eq!(sent.additional_properties, options.additional_properties);
        }
    }
}

#[tokio::test]
async fn test_chat_client_observability() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let span = probe.span(model(), test_model(), false).await;
        assert_eq!(span.name, "chat Test");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::OPERATION), "chat");
        assert_eq!(get(names::REQUEST_MODEL), "Test");
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        assert_eq!(span.get(names::INPUT_MESSAGES).is_some(), is_sensitive);
        assert_eq!(span.get(names::OUTPUT_MESSAGES).is_some(), is_sensitive);
    }
}

/// Rust has no second bag of arguments: the option of a request is the only way to choose another model than the client.
#[tokio::test]
async fn test_chat_client_observability_accepts_model_in_client_kwargs() {
    for is_streamed in [false, true] {
        let probe = Probe::new(&[]);
        let client = model().with_info(ClientInfo {
            model: Some("model-of-the-client".to_owned()),
            ..ClientInfo::default()
        });
        let options = ChatOptions {
            model: Some("override-model".to_owned()),
            ..ChatOptions::default()
        };
        let span = probe.span(client, options, is_streamed).await;
        let model = span.get(names::REQUEST_MODEL);
        assert_eq!(model.as_deref(), Some("override-model"));
    }
}

#[tokio::test]
async fn test_chat_client_observability_accepts_model_option() {
    for switches in [SENSITIVE, &[]] {
        let probe = Probe::new(switches);
        let span = probe.span(model(), test_model(), false).await;
        assert_eq!(span.get(names::REQUEST_MODEL).as_deref(), Some("Test"));
    }
}

#[tokio::test]
async fn test_chat_client_streaming_observability() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let span = probe.span(model(), test_model(), true).await;
        assert_eq!(span.name, "chat Test");
        assert_eq!(span.get(names::OPERATION).as_deref(), Some("chat"));
        assert_eq!(span.get(names::REQUEST_MODEL).as_deref(), Some("Test"));
        assert_eq!(span.get(names::INPUT_MESSAGES).is_some(), is_sensitive);
        let output = span.json(names::OUTPUT_MESSAGES);
        assert_eq!(output.is_some(), is_sensitive);
        if let Some(output) = output {
            assert_eq!(output[0]["parts"][0]["content"], "Hello world");
        }
    }
}

#[tokio::test]
async fn test_chat_client_without_model_observability() {
    without_model(false).await;
}

#[tokio::test]
async fn test_chat_client_streaming_without_model_observability() {
    without_model(true).await;
}

async fn without_model(is_streamed: bool) {
    let probe = Probe::new(&[]);
    let span = probe
        .span(model(), ChatOptions::default(), is_streamed)
        .await;
    assert_eq!(span.name, "chat unknown");
    assert_eq!(span.get(names::OPERATION).as_deref(), Some("chat"));
    assert_eq!(span.get(names::REQUEST_MODEL).as_deref(), Some("unknown"));
}

#[tokio::test]
async fn test_chat_client_observability_provider_name_under_baseline_semconv() {
    let probe = Probe::new(BASELINE);
    let span = probe.span(model(), test_model(), false).await;
    assert!(span.get(names::SYSTEM).is_some());
    assert_eq!(span.get(names::PROVIDER_NAME), None);
}

#[tokio::test]
async fn test_get_span_attributes_uses_provider_name_under_latest_semconv() {
    let probe = Probe::new(&[]);
    let span = probe.span(model(), test_model(), false).await;
    let provider = span.get(names::PROVIDER_NAME);
    assert_eq!(provider.as_deref(), Some("test_provider"));
    assert_eq!(span.get(names::SYSTEM), None);
}

#[tokio::test]
async fn test_get_span_attributes_uses_system_under_baseline_semconv() {
    let probe = Probe::new(BASELINE);
    let span = probe.span(model(), test_model(), false).await;
    let provider = span.get(names::SYSTEM);
    assert_eq!(provider.as_deref(), Some("test_provider"));
    assert_eq!(span.get(names::PROVIDER_NAME), None);
}

#[tokio::test]
async fn test_get_span_creates_span() {
    let probe = Probe::new(&[]);
    let span = probe.span(model(), test_model(), false).await;
    assert!(span.name.contains("Test"));
}

#[tokio::test]
async fn test_get_span_attributes() {
    let probe = Probe::new(&[]);
    let span = probe.span(model(), test_model(), false).await;
    assert_eq!(span.get(names::OPERATION).as_deref(), Some("chat"));
    let address = span.get(names::SERVER_ADDRESS);
    assert_eq!(address.as_deref(), Some("test.example.com"));
    assert_eq!(span.get(names::CHOICE_COUNT).as_deref(), Some("1"));
}

#[tokio::test]
async fn test_chat_client_when_disabled() {
    when_disabled(false).await;
}

#[tokio::test]
async fn test_chat_client_streaming_when_disabled() {
    when_disabled(true).await;
}

async fn when_disabled(is_streamed: bool) {
    let probe = Probe::new(&[("ENABLE_INSTRUMENTATION", "false")]);
    let request = probe.request(test_model(), is_streamed);
    let answer = run(model(), request).await.unwrap();
    assert!(!answer.text().is_empty());
    assert!(probe.recording.spans().is_empty());
    assert!(probe.recording.messages().is_empty());
}

#[tokio::test]
async fn test_enable_instrumentation_controls_message_event_emission() {
    let latest = "gen_ai_latest_experimental";
    for case in 0..16_u8 {
        let is_sensitive = case & 1 != 0;
        let is_streamed = case & 2 != 0;
        let with_events = case & 4 != 0;
        let is_latest = case & 8 != 0;
        let conventions = if is_latest { latest } else { "" };
        let probe = Probe::new(&[("OTEL_SEMCONV_STABILITY_OPT_IN", conventions)]);
        probe.telemetry.enable(Enable {
            sensitive: Some(is_sensitive),
            message_events: Some(with_events),
            force: false,
        });
        let span = probe.span(model(), test_model(), is_streamed).await;
        let events = probe.recording.messages();
        let event_names: Vec<_> = events.iter().map(|event| event.name).collect();
        let expected: &[&str] = match (with_events && is_sensitive, is_streamed) {
            (true, true) => &["gen_ai.user.message", "gen_ai.choice"],
            (true, false) => &["gen_ai.user.message"],
            (false, _) => &[],
        };
        assert_eq!(event_names, expected, "{case}");
        if let Some(first) = events.first() {
            assert_eq!(first.body, json!({"content": "Test message"}));
        }
        let has_messages = is_sensitive && is_latest;
        assert_eq!(span.get(names::INPUT_MESSAGES).is_some(), has_messages);
        assert_eq!(span.get(names::OUTPUT_MESSAGES).is_some(), has_messages);
    }
}

/// Reads a request that no span records.
async fn unseen(is_streamed: bool) {
    let probe = Probe::of(Recorder::start_without_spans(), SENSITIVE);
    let request = probe.request(test_model(), is_streamed);
    run(model(), request).await.unwrap();
    assert!(probe.recording.messages().is_empty());
    let metric = &agent_framework_core::telemetry::metrics::OPERATION_DURATION;
    assert_eq!(probe.recording.measured(metric).len(), 1);
}

#[tokio::test]
async fn test_chat_capture_messages_skipped_when_span_not_recording() {
    unseen(false).await;
}

#[tokio::test]
async fn test_chat_streaming_capture_messages_skipped_when_span_not_recording() {
    unseen(true).await;
}

#[tokio::test]
async fn test_chat_capture_messages_called_when_span_recording() {
    let probe = Probe::new(SENSITIVE);
    let span = probe.span(model(), test_model(), false).await;
    assert!(!probe.recording.messages().is_empty());
    assert!(span.get(names::INPUT_MESSAGES).is_some());
    assert!(span.get(names::OUTPUT_MESSAGES).is_some());
    let metric = &agent_framework_core::telemetry::metrics::OPERATION_DURATION;
    assert_eq!(probe.recording.measured(metric).len(), 1);
}
