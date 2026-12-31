use std::collections::BTreeMap;

use agent_framework_skills::{InlineSkill, Skill};

use super::super::support::{frontmatter, skill};

#[test]
fn test_basic_construction_defaults() {
    let skill = skill("my-skill", "A description.", "Do it.");
    let facts = skill.frontmatter();
    assert_eq!(facts.name(), "my-skill");
    assert_eq!(facts.description(), "A description.");
    assert_eq!(facts.license, None);
    assert_eq!(facts.compatibility(), None);
    assert_eq!(facts.allowed_tools, None);
    assert_eq!(facts.metadata, None);
}

#[test]
fn test_all_fields_on_inline_skill() {
    let mut facts = frontmatter("my-skill", "A description.");
    facts.license = Some("MIT".into());
    facts
        .set_compatibility(Some("Works with GPT-4".into()))
        .unwrap();
    facts.allowed_tools = Some("tool1 tool2".into());
    let metadata = [("author", "test"), ("version", "1.0")]
        .map(|(key, value)| (key.to_owned(), value.to_owned()));
    facts.metadata = Some(BTreeMap::from(metadata.clone()));
    let skill = InlineSkill::new(facts, "Do it.");
    let facts = skill.frontmatter();
    assert_eq!(facts.license.as_deref(), Some("MIT"));
    assert_eq!(facts.compatibility(), Some("Works with GPT-4"));
    assert_eq!(facts.allowed_tools.as_deref(), Some("tool1 tool2"));
    assert_eq!(facts.metadata, Some(BTreeMap::from(metadata)));
}

#[test]
fn test_compatibility_too_long_raises() {
    let mut facts = frontmatter("my-skill", "A description.");
    facts.set_compatibility(Some("a".repeat(501))).unwrap_err();
}

#[test]
fn test_compatibility_exactly_max_length() {
    let mut facts = frontmatter("my-skill", "A description.");
    facts.set_compatibility(Some("a".repeat(500))).unwrap();
    let skill = InlineSkill::new(facts, "Do it.");
    assert_eq!(
        skill.frontmatter().compatibility(),
        Some("a".repeat(500).as_str())
    );
}
