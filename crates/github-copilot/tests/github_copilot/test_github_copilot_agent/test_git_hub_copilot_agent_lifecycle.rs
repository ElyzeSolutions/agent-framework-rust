use agent_framework_core::Environment;
use agent_framework_core::types::ErrorKind;
use agent_framework_github_copilot::copilot_sdk::{
    OtelExporterType, OtlpHttpProtocol, TelemetryConfig,
};
use agent_framework_github_copilot::{GitHubCopilotAgent, ProgramCommand, ProgramOptions};
use agent_framework_testkit::{Logs, in_time};
use serde_json::{Value, json};

use crate::common::{FakeCopilot, program};

/// The command that starts the program with these settings.
async fn command(options: ProgramOptions, environment: Environment) -> ProgramCommand {
    let fake = FakeCopilot::usual();
    let builder = fake.builder().program(options).environment(environment);
    in_time(builder.build().unwrap().start()).await.unwrap();
    fake.commands().remove(0)
}

fn variable<'a>(command: &'a ProgramCommand, name: &str) -> Option<&'a str> {
    command.environment.get(name)?.to_str()
}

fn telemetry_from(text: &str) -> Environment {
    Environment::empty().with("GITHUB_COPILOT_TELEMETRY", text)
}

#[tokio::test]
async fn test_start_creates_client() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    assert!(!agent.is_started().await);
    in_time(agent.start()).await.unwrap();
    assert!(agent.is_started().await);
    assert_eq!(fake.commands().len(), 1);
    assert_eq!(fake.living(), 1);
}

#[tokio::test]
async fn test_start_uses_existing_client() {
    let fake = FakeCopilot::usual();
    let agent = GitHubCopilotAgent::builder().client(fake.client("/work"));
    let agent = agent.build().unwrap();
    in_time(agent.start()).await.unwrap();
    assert!(agent.is_started().await);
    assert_eq!(fake.commands().len(), 0);
}

#[tokio::test]
async fn test_start_idempotent() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    in_time(agent.start()).await.unwrap();
    in_time(agent.start()).await.unwrap();
    assert_eq!(fake.commands().len(), 1);
    assert_eq!(fake.sent("status.get").len(), 1);
}

#[tokio::test]
async fn test_stop_cleans_up() {
    let agent = FakeCopilot::usual().agent();
    in_time(agent.start()).await.unwrap();
    in_time(agent.stop()).await;
    assert!(!agent.is_started().await);
}

/// `stop` takes the place of the end of the block.
#[tokio::test]
async fn test_context_manager() {
    let fake = FakeCopilot::usual();
    let agent = GitHubCopilotAgent::builder().client(fake.client("/work"));
    let agent = agent.build().unwrap();
    in_time(agent.start()).await.unwrap();
    in_time(agent.stop()).await;
    assert!(!agent.is_started().await);
    assert_eq!(fake.living(), 1, "the client belongs to the caller");
}

#[tokio::test]
async fn test_stop_calls_client_stop_when_agent_owns_client() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    in_time(agent.start()).await.unwrap();
    in_time(agent.stop()).await;
    assert_eq!(fake.living(), 0);
    assert_eq!(fake.asked_to_end(), 1);
}

/// The SDK 2 needs 1.0.113, and the SDK of the Python package needs 1.0.85. So the numbers here are other ones.
#[tokio::test]
async fn test_start_accepts_supported_cli_version() {
    for version in ["1.0.113", "1.0.113-3", "1.0.117-0.unstable.abc", "2.0.0"] {
        let agent = FakeCopilot::usual().version(version).agent();
        in_time(agent.start()).await.unwrap();
        assert!(agent.is_started().await, "{version}");
    }
}

#[tokio::test]
async fn test_start_rejects_old_or_unreadable_cli_version() {
    let versions = ["1.0.64", "1.0.112", "0.9.999", "dev", ""].map(Value::from);
    for version in versions.into_iter().chain([Value::Null]) {
        let fake = FakeCopilot::usual().version(version.clone());
        let agent = GitHubCopilotAgent::builder().client(fake.client("/work"));
        let agent = agent.build().unwrap();
        let error = in_time(agent.start()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Agent);
        let text = error.to_string();
        assert!(
            text.contains("version 1.0.113 or higher is required"),
            "{text}"
        );
        assert!(!agent.is_started().await, "{version}");
        assert_eq!(fake.living(), 1, "the client belongs to the caller");
    }
}

#[tokio::test]
async fn test_start_rejects_when_cli_status_fails() {
    let agent = FakeCopilot::usual()
        .failing("status.get", "status.get not supported")
        .agent();
    let error = in_time(agent.start()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
    assert!(error.to_string().contains("could not be determined"));
    assert!(!agent.is_started().await);
}

#[tokio::test]
async fn test_start_stops_owned_client_on_unsupported_cli_version() {
    let fake = FakeCopilot::usual().version("1.0.64");
    in_time(fake.agent().start()).await.unwrap_err();
    fake.until(|fake| fake.living() == 0).await;
}

#[tokio::test]
async fn test_start_stops_owned_client_when_cancelled_during_version_check() {
    let fake = FakeCopilot::usual().silent("status.get");
    let agent = fake.agent();
    tokio::select! {
        _ = agent.start() => panic!("the version check does not end"),
        () = fake.until(|fake| fake.sent("status.get").len() == 1) => {}
    }
    fake.until(|fake| fake.living() == 0).await;
    assert!(!agent.is_started().await);
}

#[tokio::test]
async fn test_start_concurrent_calls_check_version_once() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    let (one, two) = in_time(async { tokio::join!(agent.start(), agent.start()) }).await;
    one.and(two).unwrap();
    assert_eq!(fake.commands().len(), 1);
    assert_eq!(fake.sent("status.get").len(), 1);
    assert_eq!(fake.living(), 1);
    assert!(agent.is_started().await);
}

#[tokio::test]
async fn test_start_creates_client_with_options() {
    let options = ProgramOptions {
        cli_path: Some("/custom/path".into()),
        log_level: Some("debug".into()),
        ..ProgramOptions::default()
    };
    let command = command(options, Environment::empty()).await;
    assert_eq!(command.program.to_str(), Some("/custom/path"));
    let arguments = command.arguments;
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["--log-level", "debug"])
    );
}

#[tokio::test]
async fn test_start_passes_base_directory_to_client() {
    let options = ProgramOptions {
        base_directory: Some("/custom/copilot/home".into()),
        ..program()
    };
    let command = command(options, Environment::empty()).await;
    assert_eq!(
        variable(&command, "COPILOT_HOME"),
        Some("/custom/copilot/home")
    );
}

#[tokio::test]
async fn test_start_passes_telemetry_to_client() {
    let mut telemetry = TelemetryConfig::default();
    telemetry.exporter_type = Some(OtelExporterType::OtlpHttp);
    telemetry.otlp_endpoint = Some("http://localhost:4318".into());
    telemetry.otlp_protocol = Some(OtlpHttpProtocol::HttpJson);
    telemetry.capture_content = Some(true);
    let options = ProgramOptions {
        telemetry: Some(telemetry),
        ..program()
    };
    let command = command(options, Environment::empty()).await;
    for (name, value) in [
        ("COPILOT_OTEL_ENABLED", "true"),
        ("COPILOT_OTEL_EXPORTER_TYPE", "otlp-http"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://localhost:4318"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json"),
        ("OTEL_INSTRUMENTATION_GENAI_CAPTURE_CONTENT", "SPAN_ONLY"),
    ] {
        assert_eq!(variable(&command, name), Some(value), "{name}");
    }
}

#[tokio::test]
async fn test_start_parses_json_telemetry_string() {
    let telemetry = json!({
        "exporter_type": "otlp-http",
        "otlp_endpoint": "http://localhost:4318",
        "capture_content": true,
    });
    let command = command(program(), telemetry_from(&telemetry.to_string())).await;
    let endpoint = variable(&command, "OTEL_EXPORTER_OTLP_ENDPOINT");
    assert_eq!(endpoint, Some("http://localhost:4318"));
    let exporter = variable(&command, "COPILOT_OTEL_EXPORTER_TYPE");
    assert_eq!(exporter, Some("otlp-http"));
}

#[tokio::test]
async fn test_start_ignores_malformed_telemetry_string() {
    let logs = Logs::start();
    let command = command(program(), telemetry_from("{not json")).await;
    assert_eq!(variable(&command, "COPILOT_OTEL_ENABLED"), None);
    assert!(logs.warnings()[0].contains("malformed GITHUB_COPILOT_TELEMETRY"));
}

#[tokio::test]
async fn test_start_ignores_non_object_telemetry_string() {
    let logs = Logs::start();
    let command = command(program(), telemetry_from("[1, 2]")).await;
    assert_eq!(variable(&command, "COPILOT_OTEL_ENABLED"), None);
    assert!(logs.warnings()[0].contains("invalid GITHUB_COPILOT_TELEMETRY"));
}

#[tokio::test]
async fn test_start_base_directory_not_set_when_unspecified() {
    // Only when the process that runs the tests has the variable, the program gets it.
    let command = command(program(), Environment::empty()).await;
    let known = std::env::var("COPILOT_HOME").ok();
    assert_eq!(variable(&command, "COPILOT_HOME"), known.as_deref());
}

#[tokio::test]
async fn test_start_base_directory_from_env_variable() {
    let environment =
        Environment::empty().with("GITHUB_COPILOT_BASE_DIRECTORY", "/env/copilot/home");
    let command = command(program(), environment).await;
    assert_eq!(
        variable(&command, "COPILOT_HOME"),
        Some("/env/copilot/home")
    );
}
