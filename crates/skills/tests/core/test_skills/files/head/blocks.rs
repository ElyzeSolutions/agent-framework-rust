//! Texts of more than one line.

mod test_extract_frontmatter_block_scalars {
    use super::super::*;

    fn describes(description: &str, expected: &str) {
        let frontmatter = accepted(&format!("name: test-skill\ndescription: {description}"));
        assert_eq!(frontmatter.description(), expected);
    }

    #[test]
    fn test_literal_block_scalar() {
        describes("|\n  Line one\n  Line two", "Line one\nLine two\n");
    }

    #[test]
    fn test_terminal_block_chomping_preserves_yaml_content() {
        for (indicator, expected) in [("|-", "Read"), ("|", "Read\n"), ("|+", "Read\n\n\n")] {
            for newline in NEWLINES {
                let fields = format!("name: test-skill\ndescription: {indicator}\n  Read\n\n");
                let frontmatter = accepted(&fields.replace('\n', newline));
                assert_eq!(frontmatter.description(), expected);
            }
        }
    }

    #[test]
    fn test_folded_block_scalar() {
        describes(
            ">\n  This is a multi-line\n  description block",
            "This is a multi-line description block\n",
        );
    }

    #[test]
    fn test_literal_strip_chomping() {
        describes("|-\n  No trailing newline", "No trailing newline");
    }

    #[test]
    fn test_folded_strip_chomping() {
        let folded = ">-\n  Folded with\n  strip chomping";
        describes(folded, "Folded with strip chomping");
    }

    #[test]
    fn test_literal_keep_chomping() {
        describes("|+\n  Keep trailing", "Keep trailing\n");
    }

    #[test]
    fn test_folded_keep_chomping() {
        describes(">+\n  Keep trailing\n  newline", "Keep trailing newline\n");
    }

    #[test]
    fn test_block_scalar_no_continuation_lines() {
        let error = refused("name: test-skill\ndescription: |\nlicense: MIT");
        assert!(error.contains("description cannot be empty"), "{error}");
    }

    #[test]
    fn test_block_scalar_varying_indentation() {
        describes(
            "|\n    Line with 4-space indent\n    Line with 4-space indent",
            "Line with 4-space indent\nLine with 4-space indent\n",
        );
    }

    #[test]
    fn test_folded_block_scalar_real_skill_format() {
        let text = "---\nname: python-development\ndescription: >\n  \
            Coding standards, conventions, and patterns for developing Python code in the\n  \
            Agent Framework repository. Use this when writing or modifying Python source\n  \
            files in the python/ directory.\n---\n\n# Python Development Standards\n";
        assert_eq!(
            read(text).unwrap().description(),
            "Coding standards, conventions, and patterns for developing Python code in the \
             Agent Framework repository. Use this when writing or modifying Python source \
             files in the python/ directory.\n"
        );
    }

    #[test]
    fn test_block_scalar_with_other_fields_after() {
        let fields = "name: test-skill\ndescription: >\n  A folded\n  description\nlicense: MIT";
        let frontmatter = accepted(fields);
        assert_eq!(frontmatter.description(), "A folded description\n");
        assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
    }

    #[test]
    fn test_plain_value_unchanged() {
        describes("A simple description.", "A simple description.");
    }

    #[test]
    fn test_block_scalar_content_with_colons() {
        describes(
            "|\n  Some text with colon: in it\n  Another: line here",
            "Some text with colon: in it\nAnother: line here\n",
        );
    }

    #[test]
    fn test_block_scalar_on_license_field() {
        let frontmatter = accepted(
            "name: test-skill\ndescription: A skill.\nlicense: >\n  Custom license\n  spanning multiple lines",
        );
        let expected = "Custom license spanning multiple lines\n";
        assert_eq!(frontmatter.license.as_deref(), Some(expected));
    }

    #[test]
    fn test_block_scalar_tab_indentation_rejected() {
        let error = refused(
            "name: test-skill\ndescription: |\n\tTab-indented line one\n\tTab-indented line two",
        );
        assert!(error.contains("invalid YAML frontmatter"), "{error}");
    }

    #[test]
    fn test_block_scalar_blank_line_within_block() {
        describes(
            "|\n  First paragraph\n\n  Second paragraph",
            "First paragraph\n\nSecond paragraph\n",
        );
    }
}
