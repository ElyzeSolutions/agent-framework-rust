use agent_framework_devui::{EntityKind, KnownEntity};

fn info() -> KnownEntity {
    KnownEntity::new("test-agent")
}

#[test]
fn constructor_with_id_sets_id_property() {
    assert_eq!(info().id, "test-agent");
}

#[test]
fn constructor_with_description_sets_description_property() {
    let info = info().description("A test agent");
    assert_eq!(info.description.as_deref(), Some("A test agent"));
}

#[test]
fn constructor_without_description_description_is_null() {
    assert_eq!(info().description, None);
}

#[test]
fn name_not_set_defaults_to_id() {
    assert_eq!(info().name, "test-agent");
}

#[test]
fn name_set_returns_custom_value() {
    assert_eq!(info().name("Custom Name").name, "Custom Name");
}

#[test]
fn type_not_set_defaults_to_agent() {
    assert_eq!(info().kind, EntityKind::Agent);
}

#[test]
fn type_set_returns_custom_value() {
    assert_eq!(info().workflow().kind.as_str(), "workflow");
}

#[test]
fn framework_not_set_defaults_to_agent_framework() {
    assert_eq!(info().framework, "agent_framework");
}

#[test]
fn framework_set_returns_custom_value() {
    let info = info().framework("custom_framework");
    assert_eq!(info.framework, "custom_framework");
}

#[test]
fn equality_same_values_are_equal() {
    let info = || KnownEntity::new("agent").description("description");
    assert_eq!(info(), info());
}

#[test]
fn equality_different_ids_are_not_equal() {
    assert_ne!(KnownEntity::new("agent1"), KnownEntity::new("agent2"));
}

#[test]
fn with_expression_modifies_property_creates_new_instance() {
    let original = info().description("Original description");
    let modified = original.clone().description("Modified description");
    assert_eq!(
        original.description.as_deref(),
        Some("Original description")
    );
    assert_eq!(
        modified.description.as_deref(),
        Some("Modified description")
    );
    assert_eq!(original.id, modified.id);
}
