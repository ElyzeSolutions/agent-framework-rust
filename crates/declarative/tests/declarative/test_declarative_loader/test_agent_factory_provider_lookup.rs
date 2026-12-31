use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_declarative::AgentFactory;
use agent_framework_testkit::FakeClient;

#[test]
fn test_provider_lookup_error_for_unknown_provider() {
    let yaml = "
kind: Prompt
name: TestAgent
instructions: Test agent
model:
  id: test-model
  provider: UnknownProvider
  apiType: UnknownApiType
";
    // A client of the program does not take the place of a provider that the author named.
    for factory in [
        AgentFactory::new(),
        AgentFactory::new().client(FakeClient::default()),
    ] {
        let error = factory.agent_from_yaml(yaml).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Agent);
        let expected = "Unsupported provider type: UnknownProvider.UnknownApiType";
        assert_eq!(error.message(), expected);
    }
}

#[test]
fn test_additional_mappings_override_default() {
    let factory = AgentFactory::new()
        .provider("CustomProvider.Chat", |_| panic!("the first one"))
        .provider("CustomProvider.Chat", |request| {
            assert_eq!(request.provider(), "CustomProvider.Chat");
            assert_eq!(request.model(), "test-model");
            Ok(Arc::new(FakeClient::default()))
        });
    let names: Vec<_> = factory.provider_names().collect();
    assert_eq!(names, ["CustomProvider.Chat"]);
    let yaml = "{kind: Prompt, model: {id: test-model, provider: CustomProvider, apiType: Chat}}";
    let agent = factory.agent_from_yaml(yaml).unwrap();
    assert_eq!(agent.options().model.as_deref(), Some("test-model"));
}
