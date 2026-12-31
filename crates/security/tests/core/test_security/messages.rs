//! Messages with a label.

mod test_labeled_message {
    use agent_framework_security::{Confidentiality, Integrity, Label, LabeledMessage};
    use serde_json::json;

    #[test]
    fn test_create_user_message_defaults_to_trusted() {
        let message = LabeledMessage::new("user", "Hello!");
        assert_eq!(message.role, "user");
        assert_eq!(message.label.integrity, Integrity::Trusted);
        assert!(message.is_trusted());
    }

    #[test]
    fn test_create_system_message_defaults_to_trusted() {
        let message = LabeledMessage::new("system", "You are an assistant.");
        assert_eq!(message.label.integrity, Integrity::Trusted);
    }

    #[test]
    fn test_create_tool_message_defaults_to_untrusted() {
        let message = LabeledMessage::new("tool", "External API result");
        assert_eq!(message.label.integrity, Integrity::Untrusted);
        assert!(!message.is_trusted());
    }

    #[test]
    fn test_create_assistant_message_no_sources() {
        let message = LabeledMessage::new("assistant", "I'll help you.");
        assert_eq!(message.label.integrity, Integrity::Trusted);
    }

    #[test]
    fn test_create_assistant_message_with_untrusted_source() {
        let sources = vec![Label::untrusted()];
        let message = LabeledMessage::from_sources("assistant", "Based on the data...", sources);
        assert_eq!(message.label.integrity, Integrity::Untrusted);
    }

    #[test]
    fn test_explicit_label_overrides_inference() {
        let label = Label::new(Integrity::Untrusted, Confidentiality::Private);
        let message = LabeledMessage::new("user", "Hello").with_label(label);
        assert_eq!(message.label.integrity, Integrity::Untrusted);
        assert_eq!(message.label.confidentiality, Confidentiality::Private);
    }

    #[test]
    fn test_message_serialization() {
        let mut message = LabeledMessage::new("user", "Hello");
        message.message_index = Some(5);
        message.metadata.insert("key".to_owned(), json!("value"));
        let data = serde_json::to_value(message).unwrap();
        assert_eq!(data["role"], "user");
        assert_eq!(data["content"], "Hello");
        assert_eq!(data["message_index"], 5);
        assert_eq!(data["security_label"]["integrity"], "trusted");
    }

    #[test]
    fn test_message_deserialization() {
        let data = json!({
            "role": "tool",
            "content": "API result",
            "security_label": {"integrity": "untrusted", "confidentiality": "public"},
            "message_index": 3,
        });
        let message: LabeledMessage = serde_json::from_value(data).unwrap();
        assert_eq!(message.role, "tool");
        assert_eq!(message.label.integrity, Integrity::Untrusted);
        assert_eq!(message.message_index, Some(3));
    }

    #[test]
    fn test_from_message_convenience_method() {
        let data = json!({"role": "user", "content": "What's the weather?"});
        let message = LabeledMessage::from_json(&data, Some(0));
        assert_eq!(message.role, "user");
        assert_eq!(message.content, "What's the weather?");
        assert_eq!(message.message_index, Some(0));
        assert!(message.is_trusted());
    }
}
