//! Who sends the telemetry.

use agent_framework_exporters::Setup;
use opentelemetry::{Key, KeyValue, Value};
use opentelemetry_sdk::Resource;

use super::{plan, settings_of_file};

const ATTRIBUTES: &str = "OTEL_RESOURCE_ATTRIBUTES";
const MARKER: &str = "microsoft.agent-framework";

fn resource(setup: &Setup, variables: &[(&str, &str)]) -> Resource {
    plan(setup, variables).resource
}

fn text(resource: &Resource, name: &'static str) -> Option<String> {
    let value = resource.get(&Key::from_static_str(name));
    value.map(|value| value.to_string())
}

#[track_caller]
fn has(resource: &Resource, name: &'static str, expected: &str) {
    assert_eq!(text(resource, name).as_deref(), Some(expected), "{name}");
}

fn with(attributes: &[(&'static str, &'static str)]) -> Setup {
    let attributes = attributes.iter();
    Setup::new().resource_attributes(attributes.map(|(name, value)| KeyValue::new(*name, *value)))
}

#[test]
fn test_create_resource_includes_agent_framework_attribute() {
    let resource = resource(&Setup::new(), &[]);
    has(&resource, MARKER, "True");
    has(&resource, "service.name", "agent_framework");
    has(&resource, "service.version", env!("CARGO_PKG_VERSION"));
    has(&resource, "telemetry.sdk.language", "rust");
    assert_eq!(text(&resource, "microsoft.foundry"), None);
}

#[test]
fn test_create_resource_agent_framework_attribute_preserves_override_precedence() {
    let variables = [(ATTRIBUTES, "microsoft.agent-framework=environment")];
    has(&resource(&Setup::new(), &variables), MARKER, "environment");
    let explicit = with(&[(MARKER, "explicit")]);
    has(&resource(&explicit, &variables), MARKER, "explicit");
    let later = explicit.resource_attributes([KeyValue::new(MARKER, "keyword")]);
    has(&resource(&later, &variables), MARKER, "keyword");
}

#[test]
fn test_create_resource_from_env() {
    let variables = [
        ("OTEL_SERVICE_NAME", "test-service"),
        ("OTEL_SERVICE_VERSION", "1.0.0"),
        (
            ATTRIBUTES,
            "deployment.environment=production,host.name=server1",
        ),
    ];
    let resource = resource(&Setup::new(), &variables);
    has(&resource, "service.name", "test-service");
    has(&resource, "service.version", "1.0.0");
    has(&resource, "deployment.environment", "production");
    has(&resource, "host.name", "server1");
}

#[test]
fn test_create_resource_with_parameters_override_env() {
    let variables = [
        ("OTEL_SERVICE_NAME", "env-service"),
        ("OTEL_SERVICE_VERSION", "0.1.0"),
    ];
    let setup = Setup::new().service_name("param-service");
    let resource = resource(&setup.service_version("2.0.0"), &variables);
    has(&resource, "service.name", "param-service");
    has(&resource, "service.version", "2.0.0");
}

#[test]
fn test_create_resource_with_custom_attributes() {
    let custom = KeyValue::new("custom_attr", "custom_value");
    let another = KeyValue::new("another_attr", 123);
    let setup = Setup::new().resource_attributes([custom, another]);
    let resource = resource(&setup, &[]);
    has(&resource, "custom_attr", "custom_value");
    let another = resource.get(&Key::from_static_str("another_attr"));
    assert_eq!(another, Some(Value::I64(123)));
}

#[test]
fn test_create_resource_explicit_values_win_over_resource_attributes_env() {
    let list = "service.name=env-service,service.version=0.0.1,deployment.environment=staging";
    let setup = with(&[("deployment.environment", "production")]);
    let setup = setup.service_name("checkout").service_version("2.0.0");
    let resource = resource(&setup, &[(ATTRIBUTES, list)]);
    has(&resource, "service.name", "checkout");
    has(&resource, "service.version", "2.0.0");
    has(&resource, "deployment.environment", "production");
}

#[test]
fn test_create_resource_env_attributes_still_apply_when_not_overridden() {
    let setup = Setup::new().service_name("checkout");
    let resource = resource(&setup, &[(ATTRIBUTES, "host.name=server1")]);
    has(&resource, "service.name", "checkout");
    has(&resource, "host.name", "server1");
}

#[test]
fn test_create_resource_attributes_param_avoids_keyword_collision() {
    let setup = with(&[
        ("service_name", "from-dict"),
        ("env_file_path", "from-dict"),
    ]);
    let resource = resource(&setup.service_name("checkout"), &[]);
    has(&resource, "service.name", "checkout");
    has(&resource, "env_file_path", "from-dict");
}

#[test]
fn test_create_resource_attributes_param_mapping_form() {
    let setup = with(&[
        ("deployment_environment", "production"),
        ("team", "platform"),
    ]);
    let resource = resource(&setup, &[]);
    has(&resource, "deployment_environment", "production");
    has(&resource, "team", "platform");
    assert_eq!(text(&resource, "attributes"), None);
}

#[test]
fn test_create_resource_with_env_file_path() {
    let settings = settings_of_file("OTEL_SERVICE_NAME=my_test_service\n");
    let resource = Setup::new().plan(&settings).unwrap().resource;
    has(&resource, "service.name", "my_test_service");
}

#[test]
fn test_observability_settings_service_name_overrides_env() {
    let setup = with(&[("deployment_environment", "test")])
        .service_name("param-service")
        .service_version("3.2.1");
    let resource = resource(&setup, &[("OTEL_SERVICE_NAME", "env-service")]);
    has(&resource, "service.name", "param-service");
    has(&resource, "service.version", "3.2.1");
    has(&resource, "deployment_environment", "test");
}

#[test]
fn test_configure_otel_providers_service_name_param() {
    let setup = with(&[("deployment_environment", "prod")])
        .service_name("my-service")
        .service_version("1.2.3")
        .console(true);
    let resource = resource(&setup, &[]);
    has(&resource, "service.name", "my-service");
    has(&resource, "service.version", "1.2.3");
    has(&resource, "deployment_environment", "prod");
}
