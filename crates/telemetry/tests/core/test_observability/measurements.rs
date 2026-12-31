//! Times and tokens of a request.

use agent_framework_core::ClientInfo;
use agent_framework_core::telemetry::metrics::{OPERATION_DURATION, TOKEN_USAGE};
use agent_framework_core::telemetry::{Amount, names};
use agent_framework_core::types::{ChatResponse, Error, ErrorKind, UsageDetails};
use agent_framework_telemetry::TelemetryConversation;

use super::{BASELINE, Probe, SENSITIVE, answer, client, model, run, test_model};

#[test]
fn test_get_duration_histogram() {
    assert_eq!(OPERATION_DURATION.name, "gen_ai.client.operation.duration");
    assert_eq!(OPERATION_DURATION.unit, "s");
    assert_eq!(OPERATION_DURATION.limits.len(), 14);
}

#[test]
fn test_get_token_usage_histogram() {
    assert_eq!(TOKEN_USAGE.name, "gen_ai.client.token.usage");
    assert_eq!(TOKEN_USAGE.unit, "tokens");
    let limits = TOKEN_USAGE
        .limits
        .iter()
        .zip(TOKEN_USAGE.limits.iter().skip(1));
    assert!(limits.into_iter().all(|(low, high)| low * 4.0 == *high));
}

/// The amounts and the kinds of the tokens of an answer.
async fn tokens(input: i64, output: i64) -> Vec<(Amount, Option<String>)> {
    let probe = Probe::new(&[]);
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output);
    let response = ChatResponse {
        usage_details: Some(usage),
        ..answer("Test")
    };
    let span = probe.span(client(response), test_model(), false).await;
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::INPUT_TOKENS), input.to_string());
    assert_eq!(get(names::OUTPUT_TOKENS), output.to_string());
    let measured = probe.recording.measured(&TOKEN_USAGE).into_iter();
    let kind =
        |one: &agent_framework_testkit::Measured| one.get(names::TOKEN_TYPE).map(str::to_owned);
    measured.map(|one| (one.amount, kind(&one))).collect()
}

fn expected(input: u64, output: u64) -> [(Amount, Option<String>); 2] {
    [
        (Amount::Tokens(input), Some("input".to_owned())),
        (Amount::Tokens(output), Some("output".to_owned())),
    ]
}

#[tokio::test]
async fn test_capture_response() {
    assert_eq!(tokens(100, 50).await, expected(100, 50));
}

#[tokio::test]
async fn test_capture_response_records_zero_token_usage() {
    assert_eq!(tokens(0, 0).await, expected(0, 0));
}

#[tokio::test]
async fn test_capture_response_with_error_type() {
    let probe = Probe::new(&[]);
    let error = Error::new(ErrorKind::InvalidValue, "wrong");
    let request = probe.request(test_model(), false);
    run(client(error), request).await.unwrap_err();
    let kind = probe.chat().get(names::ERROR_TYPE);
    assert_eq!(kind.as_deref(), Some("InvalidValue"));
}

#[tokio::test]
async fn test_filter_metric_attributes() {
    for (switches, provider) in [(SENSITIVE, names::PROVIDER_NAME), (BASELINE, names::SYSTEM)] {
        let probe = Probe::new(switches);
        let mut response = answer("Test");
        response.model = Some("gpt-4o-mini".to_owned());
        response.response_id = Some("resp_1".to_owned());
        let client = client(response).with_info(ClientInfo {
            provider: "test_provider".into(),
            server_address: Some("http://127.0.0.1:8000/v1?key=secret".to_owned()),
            ..ClientInfo::default()
        });
        let mut request = probe.request(test_model(), false);
        let values = std::mem::take(&mut request.call.values);
        request.call.values = values.with(TelemetryConversation::new("conv-123"));
        run(client, request).await.unwrap();
        let measured = probe.recording.measured(&OPERATION_DURATION);
        let mut allowed = vec![
            names::OPERATION,
            provider,
            names::REQUEST_MODEL,
            names::RESPONSE_MODEL,
            names::SERVER_ADDRESS,
            names::SERVER_PORT,
        ];
        allowed.sort_unstable();
        assert_eq!(measured[0].names(), allowed);
        assert_eq!(measured[0].get(names::SERVER_ADDRESS), Some("127.0.0.1"));
    }
}

#[tokio::test]
async fn test_capture_operation_error_keeps_only_metric_attributes() {
    let probe = Probe::new(SENSITIVE);
    let error = Error::new(ErrorKind::TimedOut, "slow");
    let mut request = probe.request(test_model(), false);
    let values = std::mem::take(&mut request.call.values);
    request.call.values = values.with(TelemetryConversation::new("conv-1"));
    run(client(error), request).await.unwrap_err();
    let measured = probe.recording.measured(&OPERATION_DURATION);
    assert_eq!(measured.len(), 1);
    let mut allowed = vec![
        names::OPERATION,
        names::PROVIDER_NAME,
        names::REQUEST_MODEL,
        names::SERVER_ADDRESS,
        names::ERROR_TYPE,
    ];
    allowed.sort_unstable();
    assert_eq!(measured[0].names(), allowed);
    assert_eq!(measured[0].get(names::ERROR_TYPE), Some("TimedOut"));
}

/// A program without a sink has no measurements. The requests work as before, also a failed one.
#[tokio::test]
async fn test_capture_operation_error_without_histogram_or_duration() {
    let settings = agent_framework_core::Settings::new("")
        .with_environment(agent_framework_core::Environment::empty());
    let telemetry = agent_framework_core::telemetry::Telemetry::new(&settings).unwrap();
    let probe = Probe {
        telemetry,
        ..Probe::new(&[])
    };
    let error = Error::new(ErrorKind::InvalidValue, "x");
    let request = probe.request(test_model(), false);
    run(client(error), request).await.unwrap_err();
    let request = probe.request(test_model(), true);
    run(model(), request).await.unwrap();
    assert!(probe.recording.measured(&OPERATION_DURATION).is_empty());
    assert_eq!(probe.recording.spans().len(), 2);
}
