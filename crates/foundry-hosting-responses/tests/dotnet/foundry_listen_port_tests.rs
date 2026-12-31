//! `FoundryListenPortTests.cs`: the port of a server in the service.

use agent_framework_core::Environment;
use agent_framework_foundry_hosting::HostConfig;

fn hosted() -> Environment {
    Environment::empty().with("FOUNDRY_HOSTING_ENVIRONMENT", "azureai-assets-v2")
}

#[test]
fn add_foundry_responses_when_hosted_listens_on_foundry_port() {
    let config = HostConfig::read(&hosted()).unwrap();
    assert!(config.is_hosted);
    assert_eq!(config.port, 8088);
}

#[test]
fn add_foundry_responses_when_hosted_with_port_set_listens_on_configured_port() {
    let config = HostConfig::read(&hosted().with("PORT", "9000")).unwrap();
    assert_eq!(config.port, 9000);
}

#[test]
fn add_foundry_responses_when_hosted_with_invalid_port_throws() {
    for port in ["not-a-port", "70000", "0"] {
        let error = HostConfig::read(&hosted().with("PORT", port)).unwrap_err();
        assert!(error.message().contains("PORT"), "{error}");
    }
}
