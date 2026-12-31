//! Which heads make a skill.

mod test_try_parse_skill_document {
    use super::super::*;

    #[test]
    fn test_valid_skill() {
        let text =
            "---\nname: test-skill\ndescription: A test skill.\n---\n# Body\nInstructions here.";
        let frontmatter = read(text).unwrap();
        assert_eq!(frontmatter.name(), "test-skill");
        assert_eq!(frontmatter.description(), "A test skill.");
    }

    #[test]
    fn test_quoted_values() {
        let frontmatter = accepted("name: \"test-skill\"\ndescription: 'A test skill.'");
        assert_eq!(frontmatter.name(), "test-skill");
        assert_eq!(frontmatter.description(), "A test skill.");
    }

    #[test]
    fn test_utf8_bom() {
        let text = document("name: test-skill\ndescription: A test skill.");
        let frontmatter = read(&format!("\u{FEFF}{text}")).unwrap();
        assert_eq!(frontmatter.name(), "test-skill");
    }

    #[test]
    fn test_missing_frontmatter() {
        let error = read("# Just a markdown file\nNo frontmatter here.").unwrap_err();
        assert_eq!(
            error.message(),
            "SKILL.md at 'test.md' does not contain valid YAML frontmatter delimited by '---'"
        );
    }

    #[test]
    fn test_missing_name() {
        assert_eq!(
            refused("description: A test skill."),
            "Skill from 'test.md' is missing a name."
        );
    }

    #[test]
    fn test_missing_description() {
        assert_eq!(
            refused("name: test-skill"),
            "Skill 'test-skill' from 'test.md' is missing a description."
        );
    }

    fn refuses_name(name: &str) {
        let error = refused(&format!("name: {name}\ndescription: A test skill."));
        let expected = format!("SKILL.md at 'test.md': Invalid skill name '{name}'");
        assert!(error.starts_with(&expected), "{error}");
    }

    #[test]
    fn test_invalid_name_uppercase() {
        refuses_name("Test-Skill");
    }

    #[test]
    fn test_invalid_name_starts_with_hyphen() {
        refuses_name("-test-skill");
    }

    #[test]
    fn test_invalid_name_ends_with_hyphen() {
        refuses_name("test-skill-");
    }

    #[test]
    fn test_name_too_long() {
        refuses_name(&"a".repeat(65));
    }

    #[test]
    fn test_description_too_long() {
        let error = refused(&format!(
            "name: test-skill\ndescription: {}",
            "a".repeat(1025)
        ));
        assert!(error.contains("invalid description"), "{error}");
    }

    #[test]
    fn test_extra_fields_parsed() {
        let fields = "name: test-skill\ndescription: A test skill.\nauthor: someone\nversion: 1.0";
        assert_eq!(accepted(fields).name(), "test-skill");
    }
}

mod test_extract_frontmatter_edge_cases {
    use super::super::*;

    #[test]
    fn test_whitespace_only_name() {
        let error = refused("name: '   '\ndescription: A skill.");
        assert!(error.contains("name cannot be empty"), "{error}");
    }

    #[test]
    fn test_whitespace_only_description() {
        let error = refused("name: test-skill\ndescription: '   '");
        assert!(error.contains("description cannot be empty"), "{error}");
    }

    #[test]
    fn test_name_exactly_max_length() {
        let name = "a".repeat(64);
        let frontmatter = accepted(&format!("name: {name}\ndescription: A skill."));
        assert_eq!(frontmatter.name(), name);
    }

    #[test]
    fn test_description_exactly_max_length() {
        let description = "a".repeat(1024);
        let frontmatter = accepted(&format!("name: test-skill\ndescription: {description}"));
        assert_eq!(frontmatter.description(), description);
    }
}

mod test_validate_skill_metadata {
    use super::super::*;

    /// Python has one function for the two values. Here they are the two values of a head.
    fn check(name: Option<&str>, description: Option<&str>) -> Result<SkillFrontmatter, String> {
        let line = |field, value: Option<&str>| {
            value.map_or_else(String::new, |value| format!("{field}: '{value}'\n"))
        };
        let fields = line("name", name) + &line("description", description) + "author: me";
        read(&document(&fields)).map_err(|error| error.message().to_owned())
    }

    fn is_refused(name: Option<&str>, description: Option<&str>, expected: &str) {
        let error = check(name, description).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }

    #[test]
    fn test_valid_metadata() {
        check(Some("my-skill"), Some("A description.")).unwrap();
    }

    #[test]
    fn test_none_name() {
        is_refused(None, Some("desc"), "missing a name");
    }

    #[test]
    fn test_empty_name() {
        is_refused(Some(""), Some("desc"), "name cannot be empty");
    }

    #[test]
    fn test_whitespace_only_name() {
        is_refused(Some("   "), Some("desc"), "name cannot be empty");
    }

    #[test]
    fn test_name_at_max_length() {
        check(Some(&"a".repeat(64)), Some("desc")).unwrap();
    }

    #[test]
    fn test_name_exceeds_max_length() {
        is_refused(Some(&"a".repeat(65)), Some("desc"), "Invalid skill name");
    }

    #[test]
    fn test_name_with_uppercase() {
        is_refused(Some("BadName"), Some("desc"), "Invalid skill name");
    }

    #[test]
    fn test_name_starts_with_hyphen() {
        is_refused(Some("-bad"), Some("desc"), "Invalid skill name");
    }

    #[test]
    fn test_name_ends_with_hyphen() {
        is_refused(Some("bad-"), Some("desc"), "Invalid skill name");
    }

    #[test]
    fn test_name_with_consecutive_hyphens() {
        let name = Some("consecutive--hyphens");
        is_refused(name, Some("desc"), "Invalid skill name");
    }

    #[test]
    fn test_single_char_name() {
        check(Some("a"), Some("desc")).unwrap();
    }

    #[test]
    fn test_none_description() {
        is_refused(Some("my-skill"), None, "missing a description");
    }

    #[test]
    fn test_empty_description() {
        is_refused(Some("my-skill"), Some(""), "description cannot be empty");
    }

    #[test]
    fn test_whitespace_only_description() {
        is_refused(Some("my-skill"), Some("   "), "description cannot be empty");
    }

    #[test]
    fn test_description_at_max_length() {
        check(Some("my-skill"), Some(&"a".repeat(1024))).unwrap();
    }

    #[test]
    fn test_description_exceeds_max_length() {
        let description = "a".repeat(1025);
        is_refused(Some("my-skill"), Some(&description), "invalid description");
    }
}
