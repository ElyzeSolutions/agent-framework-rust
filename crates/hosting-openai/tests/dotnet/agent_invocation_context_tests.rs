use agent_framework_hosting::IdGenerator;

/// The server has no context of its own around the generator. It gives the two ids to each part that needs them.
#[test]
fn constructor_with_id_generator_initializes_correctly() {
    let ids = IdGenerator::new(
        Some("resp_test123".to_owned()),
        Some("conv_test456".to_owned()),
    );
    let copy = ids.clone();
    assert_eq!(copy.response_id(), "resp_test123");
    assert_eq!(copy.conversation_id(), "conv_test456");
}

#[test]
fn response_id_returns_id_generator_response_id() {
    let ids = IdGenerator::new(Some("resp_custom".to_owned()), None);
    assert_eq!(ids.response_id(), "resp_custom");
}

#[test]
fn conversation_id_returns_id_generator_conversation_id() {
    let ids = IdGenerator::new(None, Some("conv_custom".to_owned()));
    assert_eq!(ids.conversation_id(), "conv_custom");
}
