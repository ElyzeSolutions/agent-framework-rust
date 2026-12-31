use std::collections::BTreeSet;

use agent_framework_hosting::IdGenerator;

fn fixed() -> IdGenerator {
    IdGenerator::new(Some("resp_test".to_owned()), Some("conv_test".to_owned()))
}

#[test]
fn generate_inherits_partition_from_generated_conversation() {
    let ids = IdGenerator::new(None, None);
    let conversation = ids.conversation_id();
    let partition = &conversation[conversation.len() - 16..];
    for prefix in ["msg", "fcout"] {
        let id = ids.next(prefix);
        assert!(
            id.starts_with(&format!("{prefix}_")) && id.ends_with(partition),
            "{id}"
        );
    }
}

#[test]
fn generate_accepts_unpartitioned_conversation_names() {
    for name in ["catalog", "conv_catalog"] {
        let ids = IdGenerator::new(None, Some(name.to_owned()));
        assert_eq!(ids.conversation_id(), name);
        let id = ids.next("msg");
        let letters = id.strip_prefix("msg_").unwrap();
        assert_eq!(letters.len(), 32);
        assert!(letters.chars().all(|letter| letter.is_ascii_alphanumeric()));
    }
}

#[test]
fn constructor_with_response_id_and_conversation_id_initializes_correctly() {
    let ids = fixed();
    assert_eq!(
        (ids.response_id(), ids.conversation_id()),
        ("resp_test", "conv_test")
    );
}

#[test]
fn constructor_with_null_ids_generates_new_ids() {
    let ids = IdGenerator::new(None, None);
    assert!(ids.response_id().starts_with("resp_"));
    assert!(ids.conversation_id().starts_with("conv_"));
}

#[test]
fn generate_with_category_includes_category() {
    assert!(fixed().next("test_category").starts_with("test_category_"));
}

#[test]
fn generate_without_category_uses_default_prefix() {
    assert!(fixed().next("").starts_with("id_"));
}

#[test]
fn generate_multiple_invocations_produces_unique_ids() {
    let ids = fixed();
    let all: BTreeSet<_> = (0..100).map(|_| ids.next("test")).collect();
    assert_eq!(all.len(), 100);
}

#[test]
fn generate_shares_partition_key() {
    let name = format!("conv_{}", "1234567890abcdef".repeat(3));
    let ids = IdGenerator::new(Some("resp_test".to_owned()), Some(name));
    let (first, second) = (ids.next("msg"), ids.next("msg"));
    assert_ne!(first, second);
    for id in [first, second] {
        let letters = id.strip_prefix("msg_").unwrap();
        assert_eq!(letters.len(), 48);
        assert!(letters.ends_with("1234567890abcdef"));
    }
}
