//! Hidden contents and the references to them.

mod test_content_variable_store {
    use agent_framework_security::{Integrity, Label, VariableStore};

    #[test]
    fn test_store_and_retrieve() {
        let store = VariableStore::standalone();
        let id = store.store("test content", &Label::untrusted()).unwrap();
        assert!(id.starts_with("var_"));
        let variable = store.get(&id).unwrap().unwrap();
        assert_eq!(variable.content, "test content");
        assert_eq!(variable.label.integrity, Integrity::Untrusted);
    }

    #[test]
    fn test_exists() {
        let store = VariableStore::standalone();
        let id = store.store("test", &Label::default()).unwrap();
        assert!(store.contains(&id).unwrap());
        assert!(!store.contains("nonexistent").unwrap());
    }

    #[test]
    fn test_retrieve_nonexistent_raises() {
        let store = VariableStore::standalone();
        assert!(store.get("nonexistent").unwrap().is_none());
    }

    #[test]
    fn test_list_variables() {
        let store = VariableStore::standalone();
        let one = store.store("content1", &Label::default()).unwrap();
        let other = store.store("content2", &Label::default()).unwrap();
        let ids = store.ids().unwrap();
        assert!(ids.contains(&one));
        assert!(ids.contains(&other));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn test_clear() {
        let store = VariableStore::standalone();
        store.store("content1", &Label::default()).unwrap();
        store.store("content2", &Label::default()).unwrap();
        store.clear().unwrap();
        assert_eq!(store.ids().unwrap().len(), 0);
    }
}

mod test_variable_reference_content {
    use agent_framework_security::{Integrity, Label, VariableReference};
    use serde_json::json;

    fn reference() -> VariableReference {
        VariableReference::new("var_abc123", Label::untrusted()).with_description("Test content")
    }

    #[test]
    fn test_create_reference() {
        let reference = reference();
        assert_eq!(reference.variable_id, "var_abc123");
        assert_eq!(reference.label.integrity, Integrity::Untrusted);
        assert_eq!(reference.description.as_deref(), Some("Test content"));
        assert_eq!(VariableReference::TYPE, "variable_reference");
    }

    #[test]
    fn test_reference_serialization() {
        let expected = json!({
            "type": "variable_reference",
            "variable_id": "var_abc123",
            "security_label": {"integrity": "untrusted", "confidentiality": "public"},
            "description": "Test content",
        });
        assert_eq!(serde_json::to_value(reference()).unwrap(), expected);
    }

    #[test]
    fn test_reference_deserialization() {
        let data = json!({
            "type": "variable_reference",
            "variable_id": "var_abc123",
            "security_label": {"integrity": "untrusted", "confidentiality": "public"},
            "description": "Test content",
        });
        let read: VariableReference = serde_json::from_value(data).unwrap();
        assert_eq!(read, reference());
    }

    #[test]
    fn test_reference_deserialization_legacy_label_key() {
        let data = json!({
            "type": "variable_reference",
            "variable_id": "var_abc123",
            "label": {"integrity": "untrusted", "confidentiality": "public"},
            "description": "Test content",
        });
        let read: VariableReference = serde_json::from_value(data).unwrap();
        assert_eq!(read, reference());
    }
}

mod test_store_untrusted_content {
    use agent_framework_security::{Confidentiality, Integrity, Label, VariableStore};

    #[test]
    fn test_store_with_label() {
        let label = Label::new(Integrity::Untrusted, Confidentiality::Private);
        let store = VariableStore::standalone();
        let reference = store.hide("test content", &label).unwrap();
        let reference = reference.with_description("Test");
        assert!(reference.variable_id.starts_with("var_"));
        assert_eq!(reference.label.integrity, Integrity::Untrusted);
        assert_eq!(reference.label.confidentiality, Confidentiality::Private);
        assert_eq!(reference.description.as_deref(), Some("Test"));
    }

    #[test]
    fn test_store_default_label() {
        let store = VariableStore::standalone();
        let reference = store.hide("test content", &Label::untrusted()).unwrap();
        assert_eq!(reference.label.integrity, Integrity::Untrusted);
        assert_eq!(reference.label.confidentiality, Confidentiality::Public);
    }
}
