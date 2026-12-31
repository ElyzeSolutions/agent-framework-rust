//! Labels, and which data may go where.

use agent_framework_core::types::JsonMap;
use serde_json::json;

mod test_content_label {
    use agent_framework_security::{Confidentiality, Integrity, Label};
    use serde_json::json;

    use super::map;

    #[test]
    fn test_create_label_defaults() {
        let label = Label::default();
        assert_eq!(label.integrity, Integrity::Trusted);
        assert_eq!(label.confidentiality, Confidentiality::Public);
        assert!(label.is_trusted());
        assert!(label.is_public());
    }

    #[test]
    fn test_create_label_custom() {
        let label = Label::new(Integrity::Untrusted, Confidentiality::Private)
            .with_metadata(map(json!({"user_id": "123"})));
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
        assert!(!label.is_trusted());
        assert!(!label.is_public());
        assert_eq!(label.metadata["user_id"], "123");
    }

    #[test]
    fn test_label_serialization() {
        let label = Label::new(Integrity::Untrusted, Confidentiality::UserIdentity)
            .with_metadata(map(json!({"source": "external"})));
        let expected = json!({
            "integrity": "untrusted",
            "confidentiality": "user_identity",
            "metadata": {"source": "external"},
        });
        assert_eq!(serde_json::to_value(label).unwrap(), expected);
    }

    #[test]
    fn test_label_deserialization() {
        let data = json!({
            "integrity": "trusted",
            "confidentiality": "private",
            "metadata": {"key": "value"},
        });
        let label: Label = serde_json::from_value(data).unwrap();
        assert_eq!(label.integrity, Integrity::Trusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
        assert_eq!(label.metadata["key"], "value");
    }
}

mod test_combine_labels {
    use agent_framework_security::{Confidentiality, Integrity, Label, PRINCIPALS, combine};
    use serde_json::json;

    use super::super::label_for;
    use super::map;

    #[test]
    fn test_combine_empty() {
        let label = combine([]);
        assert_eq!(label.integrity, Integrity::Trusted);
        assert_eq!(label.confidentiality, Confidentiality::Public);
    }

    #[test]
    fn test_combine_single() {
        let label = combine([&Label::new(Integrity::Untrusted, Confidentiality::Private)]);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
    }

    #[test]
    fn test_combine_most_restrictive_integrity() {
        let trusted = Label::default();
        let untrusted = Label::untrusted();
        let label = combine([&trusted, &untrusted, &trusted]);
        assert_eq!(label.integrity, Integrity::Untrusted);
    }

    #[test]
    fn test_combine_most_restrictive_confidentiality() {
        let of = |confidentiality| Label::new(Integrity::Trusted, confidentiality);
        let label = combine([
            &of(Confidentiality::Public),
            &of(Confidentiality::UserIdentity),
            &of(Confidentiality::Private),
        ]);
        assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
    }

    #[test]
    fn test_combine_metadata_merged() {
        let one = Label::default().with_metadata(map(json!({"key1": "value1"})));
        let other = Label::default().with_metadata(map(json!({"key2": "value2"})));
        let label = combine([&one, &other]);
        assert_eq!(label.metadata["key1"], "value1");
        assert_eq!(label.metadata["key2"], "value2");
    }

    #[test]
    fn test_combine_user_identity_principals_uses_set_union() {
        let label = combine([&label_for("user-b"), &label_for("user-a")]);
        let expected = json!([
            {"tenant_id": "tenant-a", "user_id": "user-a"},
            {"tenant_id": "tenant-a", "user_id": "user-b"},
        ]);
        assert_eq!(label.metadata[PRINCIPALS], expected);
    }
}

mod test_check_confidentiality_allowed {
    use agent_framework_core::types::JsonMap;
    use agent_framework_security::Confidentiality::{Private, Public, UserIdentity};
    use agent_framework_security::{Confidentiality, Integrity, Label, Principals};
    use serde_json::json;

    use super::super::{label_for, person_metadata, principals};

    fn is_allowed(from: Confidentiality, to: Confidentiality) -> bool {
        Label::new(Integrity::Trusted, from).may_go_to(to, None)
    }

    #[test]
    fn test_public_to_public_allowed() {
        assert!(is_allowed(Public, Public));
    }

    #[test]
    fn test_public_to_private_allowed() {
        assert!(is_allowed(Public, Private));
    }

    #[test]
    fn test_public_to_user_identity_allowed() {
        assert!(is_allowed(Public, UserIdentity));
    }

    #[test]
    fn test_private_to_public_blocked() {
        assert!(!is_allowed(Private, Public));
    }

    #[test]
    fn test_private_to_private_allowed() {
        assert!(is_allowed(Private, Private));
    }

    #[test]
    fn test_private_to_user_identity_allowed() {
        assert!(is_allowed(Private, UserIdentity));
    }

    #[test]
    fn test_user_identity_to_public_blocked() {
        assert!(!is_allowed(UserIdentity, Public));
    }

    #[test]
    fn test_user_identity_to_private_blocked() {
        assert!(!is_allowed(UserIdentity, Private));
    }

    #[test]
    fn test_matching_user_identity_to_user_identity_allowed() {
        let destination = principals("user-a");
        assert!(label_for("user-a").may_go_to(UserIdentity, Some(&destination)));
    }

    #[test]
    fn test_user_identity_requires_matching_principals() {
        let of = |metadata| Label::new(Integrity::Trusted, UserIdentity).with_metadata(metadata);
        let other_tenant = json!([{"tenant_id": "tenant-b", "user_id": "user-a"}]);
        let other_tenant = Principals::read(&other_tenant).unwrap();
        let cases = [
            (
                "other user",
                person_metadata("user-a"),
                Some(principals("user-b")),
            ),
            (
                "other tenant",
                person_metadata("user-a"),
                Some(other_tenant),
            ),
            ("no source", JsonMap::new(), Some(principals("user-a"))),
            ("no destination", person_metadata("user-a"), None),
        ];
        for (name, source, destination) in cases {
            let is_allowed = of(source).may_go_to(UserIdentity, destination.as_ref());
            assert!(!is_allowed, "{name}");
        }
    }
}

fn map(value: serde_json::Value) -> JsonMap {
    match value {
        serde_json::Value::Object(map) => map,
        other => panic!("not an object: {}", json!(other)),
    }
}
