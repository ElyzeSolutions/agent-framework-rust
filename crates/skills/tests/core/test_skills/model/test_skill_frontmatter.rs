use std::collections::BTreeMap;

use agent_framework_core::types::ErrorKind;
use agent_framework_skills::SkillFrontmatter;

use super::super::support::frontmatter;

#[test]
fn test_basic_construction() {
    let facts = SkillFrontmatter::new("my-skill", "A test skill.").unwrap();
    assert_eq!(facts.name(), "my-skill");
    assert_eq!(facts.description(), "A test skill.");
    assert_eq!(facts.license, None);
    assert_eq!(facts.compatibility(), None);
    assert_eq!(facts.allowed_tools, None);
    assert_eq!(facts.metadata, None);
}

#[test]
fn test_all_fields() {
    let mut facts = frontmatter("my-skill", "Desc.");
    facts.license = Some("MIT".into());
    facts.set_compatibility(Some("GPT-4".into())).unwrap();
    facts.allowed_tools = Some("tool1".into());
    facts.metadata = Some(BTreeMap::from([("key".into(), "val".into())]));
    assert_eq!(facts.license.as_deref(), Some("MIT"));
    assert_eq!(facts.compatibility(), Some("GPT-4"));
    assert_eq!(facts.allowed_tools.as_deref(), Some("tool1"));
    assert_eq!(facts.metadata.unwrap()["key"], "val");
}

#[test]
fn test_invalid_name_raises() {
    let error = SkillFrontmatter::new("Bad Name!", "Desc.").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(
        error.message(),
        "Invalid skill name 'Bad Name!': Must be 64 characters or fewer, using only lowercase letters, numbers, and hyphens, and \
         must not start or end with a hyphen or contain consecutive hyphens."
    );
}

#[test]
fn test_invalid_description_raises() {
    let error = SkillFrontmatter::new("my-skill", "").unwrap_err();
    assert_eq!(error.message(), "Skill description cannot be empty.");
}

#[test]
fn test_invalid_compatibility_raises() {
    let mut facts = frontmatter("my-skill", "Desc.");
    let error = facts.set_compatibility(Some("a".repeat(501))).unwrap_err();
    assert_eq!(
        error.message(),
        "Skill compatibility must be 500 characters or fewer."
    );
}

/// Python does not check a later value. Here it is checked too, so a wrong one never reaches the model.
#[test]
fn test_compatibility_can_be_reassigned() {
    let mut facts = frontmatter("my-skill", "Desc.");
    facts.set_compatibility(Some("a".repeat(500))).unwrap();
    assert_eq!(facts.compatibility(), Some("a".repeat(500).as_str()));
    facts.set_compatibility(Some("a".repeat(501))).unwrap_err();
    assert_eq!(facts.compatibility(), Some("a".repeat(500).as_str()));
}

#[test]
fn test_metadata_is_shallow_copied() {
    let mut original = BTreeMap::from([("key".to_owned(), "val".to_owned())]);
    let mut facts = frontmatter("my-skill", "Desc.");
    facts.metadata = Some(original.clone());
    original.insert("key".into(), "mutated".into());
    assert_eq!(facts.metadata.unwrap()["key"], "val");
}

#[test]
fn test_name_is_mutable() {
    let mut facts = frontmatter("my-skill", "Desc.");
    facts.set_name("other-skill").unwrap();
    assert_eq!(facts.name(), "other-skill");
    facts.set_name("Wrong").unwrap_err();
    assert_eq!(facts.name(), "other-skill");
}

#[test]
fn test_description_is_mutable() {
    let mut facts = frontmatter("my-skill", "Desc.");
    facts.set_description("Other description.").unwrap();
    assert_eq!(facts.description(), "Other description.");
    facts.set_description(" ").unwrap_err();
    assert_eq!(facts.description(), "Other description.");
}
