//! Python: `devui/tests/devui/test_deployment.py`.

use std::sync::Arc;

use agent_framework_devui::Mode;
use agent_framework_devui::deploy::{DeploymentConfig, Deployments, redact, write_dockerfile};
use agent_framework_testkit::{Logs, in_time};
use futures_util::StreamExt as _;
use serde_json::Value;

use crate::azure::{FakeAzure, URL};
use crate::site::of_type;

const GOOD: &str = "Your container app URL: \
                    https://test-app.kindfield-12345.eastus.azurecontainerapps.io\n";

/// The events of a deployment with these programs.
async fn deploy(azure: &FakeAzure) -> (Vec<Value>, Deployments) {
    let folder = tempfile::tempdir().unwrap();
    let all = Deployments::with_launcher(Arc::new(azure.clone()));
    let config = DeploymentConfig::new("test-agent", "test-rg", "test-app").unwrap();
    let events = all.deploy(config, folder.path()).unwrap();
    let events: Vec<_> = in_time(events.collect::<Vec<_>>()).await;
    (events.into_iter().map(Result::unwrap).collect(), all)
}

/// The text of the failure. The token of the app is nowhere.
async fn failure(azure: &FakeAzure) -> String {
    let logs = Logs::start();
    let (events, all) = deploy(azure).await;
    let token = azure.token();
    let last = events.last().unwrap();
    assert_eq!(last["type"], "deploy.failed");
    let row = all.list(None).remove(0);
    assert_eq!(row.status, "failed");
    let texts = [
        serde_json::to_string(&events).unwrap(),
        row.error.unwrap(),
        logs.texts().join("\n"),
    ];
    for text in texts {
        assert!(!text.contains(&token), "{text}");
    }
    last["message"].as_str().unwrap().to_owned()
}

#[test]
fn test_generate_dockerfile_omits_auth_flag_from_cmd() {
    let folder = tempfile::tempdir().unwrap();
    let file = write_dockerfile(folder.path(), Mode::User, &[]).unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    let command =
        r#"CMD ["devui", "/app/entity", "--mode", "user", "--host", "0.0.0.0", "--port", "8080"]"#;
    assert!(text.contains(command), "{text}");
    assert!(!text.contains("\"--auth"), "{text}");
    assert!(!text.contains("DEVUI_AUTH_TOKEN"), "{text}");
}

#[tokio::test]
async fn test_deploy_to_azure_redacts_token_in_command_log() {
    for (environment, option) in [("existing-env", "--environment"), ("", "--location")] {
        let logs = Logs::start();
        let azure = FakeAzure::new(environment, GOOD, 0);
        let (events, _) = deploy(&azure).await;
        assert_eq!(events.last().unwrap()["url"], URL);
        let lines = logs.texts().join("\n");
        assert!(lines.contains("Running: az containerapp up"), "{lines}");
        assert!(lines.contains("DEVUI_AUTH_TOKEN=[REDACTED]"), "{lines}");
        assert!(!lines.contains(&azure.token()), "{lines}");
        let call = azure.up();
        assert!(call.iter().any(|word| word == option), "{call:?}");
        assert!(!call.iter().any(|word| word.contains("[REDACTED]")));
    }
}

#[tokio::test]
async fn test_deploy_to_azure_redacts_cli_echoed_token() {
    let logs = Logs::start();
    let output = "Using token TOKEN for auth, again TOKEN\nYour container app URL: \
                  https://test-app.kindfield-12345.eastus.azurecontainerapps.io\n";
    let azure = FakeAzure::new("existing-env", output, 0);
    let (events, _) = deploy(&azure).await;
    assert_eq!(events.last().unwrap()["url"], URL);
    let lines = logs.texts().join("\n");
    assert!(!lines.contains(&azure.token()), "{lines}");
    assert!(lines.contains("again [REDACTED]"), "{lines}");
}

#[tokio::test]
async fn test_deploy_to_azure_failure_redacts_token() {
    let output = "ERROR: failed with DEVUI_AUTH_TOKEN=TOKEN\nERROR: bare token TOKEN leaked\n";
    let text = failure(&FakeAzure::new("", output, 1)).await;
    assert!(text.contains("Azure deployment failed"), "{text}");
    assert!(text.contains("[REDACTED]"), "{text}");
}

#[tokio::test]
async fn test_deploy_failure_flow_redacts_token() {
    let output = "ERROR: deploy blew up on TOKEN\n";
    let text = failure(&FakeAzure::new("existing-env", output, 1)).await;
    assert!(text.contains("deploy blew up on [REDACTED]"), "{text}");
}

#[tokio::test]
async fn test_deploy_to_azure_missing_fqdn_redacts_token() {
    let output = "done, token was TOKEN but no url here\n";
    let text = failure(&FakeAzure::new("existing-env", output, 0)).await;
    assert!(text.contains("Could not extract deployment URL"), "{text}");
}

#[tokio::test]
async fn test_deploy_success_keeps_real_auth_token() {
    let azure = FakeAzure::new("existing-env", GOOD, 0);
    let (events, all) = deploy(&azure).await;
    let completed = of_type(&events, "deploy.completed");
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0]["auth_token"], azure.token());
    assert_eq!(completed[0]["url"], URL);
    // Only the last event has it.
    let row = serde_json::to_string(&all.list(None)).unwrap();
    assert!(!row.contains(&azure.token()));
}

#[test]
fn test_redact_helper_handles_empty_token() {
    assert_eq!(redact("abc secret def", ""), "abc secret def");
}
