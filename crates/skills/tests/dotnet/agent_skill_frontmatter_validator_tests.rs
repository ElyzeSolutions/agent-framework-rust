//! `AgentSkillFrontmatterValidatorTests`: the rules for a skill in code.

use agent_framework_skills::SkillFrontmatter;

const DESCRIPTION: &str = "A valid description.";

fn error_of(name: &str, description: &str) -> String {
    let error = SkillFrontmatter::new(name, description).unwrap_err();
    error.message().to_owned()
}

#[test]
fn validate_name_valid_name_returns_true() {
    for name in ["my-skill", "a", "skill123", "a1b2c3", "1st"] {
        let frontmatter = SkillFrontmatter::new(name, DESCRIPTION).unwrap();
        assert_eq!(frontmatter.name(), name);
    }
}

#[test]
fn validate_name_invalid_name_returns_false() {
    for name in [
        "-leading-hyphen",
        "trailing-hyphen-",
        "has spaces",
        "UPPERCASE",
        "consecutive--hyphens",
        "special!chars",
    ] {
        let expected = format!("Invalid skill name '{name}'");
        assert!(error_of(name, DESCRIPTION).starts_with(&expected));
    }
}

#[test]
fn constructor_null_or_whitespace_name_throws_argument_exception() {
    for name in ["", "   "] {
        assert_eq!(error_of(name, DESCRIPTION), "Skill name cannot be empty.");
    }
}

#[test]
fn constructor_null_or_whitespace_description_throws_argument_exception() {
    for description in ["", "   "] {
        let error = error_of("valid-name", description);
        assert_eq!(error, "Skill description cannot be empty.");
    }
}
