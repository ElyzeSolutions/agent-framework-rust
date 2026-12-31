use agent_framework_declarative::AgentFactory;

use crate::kit::OUTPUT_SCHEMA;

#[test]
fn create_from_yaml_async_reports_unsupported_agent_when_no_factory_accepts_it_async() {
    let error = AgentFactory::new().agent_from_yaml(OUTPUT_SCHEMA);
    let error = error.unwrap_err().to_string();
    assert!(error.contains("Foundry"), "{error}");
}
