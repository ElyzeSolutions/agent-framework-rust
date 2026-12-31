//! The fields of the specification of agent skills.

mod test_extract_frontmatter_spec_fields {
    use super::super::*;

    fn with(lines: &str) -> SkillFrontmatter {
        accepted(&format!("name: test-skill\ndescription: A skill.\n{lines}"))
    }

    #[test]
    fn test_license_parsed() {
        assert_eq!(with("license: MIT").license.as_deref(), Some("MIT"));
    }

    #[test]
    fn test_compatibility_parsed() {
        let frontmatter = with("compatibility: Works with GPT-4");
        assert_eq!(frontmatter.compatibility(), Some("Works with GPT-4"));
    }

    #[test]
    fn test_compatibility_too_long_returns_none() {
        let error = refused(&format!(
            "name: test-skill\ndescription: A skill.\ncompatibility: {}",
            "a".repeat(501)
        ));
        assert!(
            error.contains("compatibility must be 500 characters or fewer"),
            "{error}"
        );
    }

    #[test]
    fn test_allowed_tools_parsed() {
        let frontmatter = with("allowed-tools: tool1 tool2 tool3");
        assert_eq!(
            frontmatter.allowed_tools.as_deref(),
            Some("tool1 tool2 tool3")
        );
    }

    #[test]
    fn test_metadata_block_parsed() {
        let frontmatter = with("metadata:\n  author: someone\n  version: 1.0");
        assert_eq!(
            pairs(&frontmatter),
            [("author", "someone"), ("version", "1.0")]
        );
    }

    #[test]
    fn test_metadata_with_quoted_values() {
        let frontmatter = with("metadata:\n  author: 'John Doe'\n  org: \"Contoso\"");
        assert_eq!(
            pairs(&frontmatter),
            [("author", "John Doe"), ("org", "Contoso")]
        );
    }

    #[test]
    fn test_no_metadata_block() {
        assert_eq!(with("license: MIT").metadata, None);
    }

    #[test]
    fn test_all_spec_fields() {
        let frontmatter = with(
            "license: Apache-2.0\ncompatibility: Works with GPT-4 and Claude\nallowed-tools: read-file write-file\n\
             metadata:\n  author: test-author\n  version: 2.0",
        );
        assert_eq!(frontmatter.name(), "test-skill");
        assert_eq!(frontmatter.description(), "A skill.");
        assert_eq!(frontmatter.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(
            frontmatter.compatibility(),
            Some("Works with GPT-4 and Claude")
        );
        let tools = Some("read-file write-file");
        assert_eq!(frontmatter.allowed_tools.as_deref(), tools);
        assert_eq!(
            pairs(&frontmatter),
            [("author", "test-author"), ("version", "2.0")]
        );
    }

    #[tokio::test]
    async fn test_file_skill_fields_populated_from_discovery() {
        use agent_framework_skills::Skill;

        let disk = super::super::super::Disk::new();
        let fields = "name: test-skill\ndescription: A test skill.\nlicense: MIT\ncompatibility: GPT-4\n\
                      allowed-tools: tool1\nmetadata:\n  key: value";
        disk.write("test-skill/SKILL.md", &document(fields));
        let skill = disk.load_one().await;
        let frontmatter = skill.frontmatter();
        assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
        assert_eq!(frontmatter.compatibility(), Some("GPT-4"));
        assert_eq!(frontmatter.allowed_tools.as_deref(), Some("tool1"));
        assert_eq!(pairs(frontmatter), [("key", "value")]);
    }

    #[test]
    fn test_metadata_children_do_not_override_top_level_fields() {
        let frontmatter = with(
            "license: MIT\nmetadata:\n  description: should not override\n  license: should not override\n  \
             name: should not override",
        );
        assert_eq!(frontmatter.name(), "test-skill");
        assert_eq!(frontmatter.description(), "A skill.");
        assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
        let expected = ["description", "license", "name"].map(|key| (key, "should not override"));
        assert_eq!(pairs(&frontmatter), expected);
    }
}
