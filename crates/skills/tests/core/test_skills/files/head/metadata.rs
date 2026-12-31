//! A wrong entry of `metadata` does not cost the skill.

mod test_try_parse_skill_document {
    use super::super::*;

    /// Reads these lines after a correct name and description.
    fn read_more(lines: &str) -> (SkillFrontmatter, Vec<String>) {
        let (frontmatter, logs) = accepted_with_logs(&format!(
            "name: test-skill\ndescription: Read files\n{lines}"
        ));
        assert_eq!(frontmatter.description(), "Read files");
        assert!(
            logs.iter().all(|line| line.starts_with("WARN ")),
            "{logs:?}"
        );
        (frontmatter, logs)
    }

    /// One line in the log, with this text.
    fn says(logs: &[String], expected: &str) {
        assert_eq!(logs.len(), 1, "{logs:?}");
        assert!(logs[0].contains(expected), "{logs:?}");
    }

    #[test]
    fn test_flow_mapping_preserves_duplicate_metadata() {
        let (frontmatter, logs) = accepted_with_logs(
            "{name: test-skill, description: Read files, \
             metadata: {author: First, author: Second, Author: Separate, enabled: true}}",
        );
        let expected = [
            ("Author", "Separate"),
            ("author", "First"),
            ("enabled", "true"),
        ];
        assert_eq!(pairs(&frontmatter), expected);
        says(&logs, "duplicate metadata key 'author'");
    }

    #[test]
    fn test_metadata_merge_key_is_skipped() {
        let (frontmatter, logs) = read_more("metadata: {<<: {author: Ignored}, author: First}");
        assert_eq!(pairs(&frontmatter), [("author", "First")]);
        says(&logs, "invalid metadata key; skipping entry");
    }

    #[test]
    fn test_invalid_metadata_mapping_only_warns() {
        for value in ["[First, Second]", "text", "42", "!!null {key: value}"] {
            let (frontmatter, logs) = read_more(&format!("metadata: {value}"));
            assert_eq!(frontmatter.metadata, None);
            says(&logs, "invalid metadata; expected a mapping");
        }
    }

    #[test]
    fn test_invalid_metadata_entries_are_skipped() {
        let (frontmatter, logs) = read_more(
            "metadata:\n  valid: Keep\n  mapping: {key: value}\n  sequence: [First, Second]\n  missing:\n  \
             tagged: !!python/name:builtins.str text\n  ? [complex, key]\n  : value\n  \
             author: {invalid: value}\n  author: First valid",
        );
        let expected = [("author", "First valid"), ("valid", "Keep")];
        assert_eq!(pairs(&frontmatter), expected);
        assert_eq!(logs.len(), 6);
        assert!(logs.iter().all(|line| line.contains("skipping entry")));
    }

    #[test]
    fn test_recursive_metadata_alias_is_skipped() {
        let (frontmatter, logs) =
            read_more("metadata: &metadata {recursive: *metadata, author: First}");
        assert_eq!(pairs(&frontmatter), [("author", "First")]);
        says(&logs, "invalid metadata value for 'recursive'");
    }

    #[test]
    fn test_metadata_surrogates_are_skipped() {
        for escape in [r"\uD800", r"\uDFFF", r"\uD83D\uDE00"] {
            for (entry, expected) in [
                (format!("\"{escape}\": Ignored"), "invalid metadata key"),
                (format!("author: \"{escape}\""), "invalid metadata value"),
            ] {
                let lines = format!("metadata:\n  {entry}\n  author: First valid");
                let (frontmatter, logs) = read_more(&lines);
                assert_eq!(pairs(&frontmatter), [("author", "First valid")]);
                says(&logs, expected);
            }
        }
    }

    #[test]
    fn test_duplicate_metadata_keeps_first_value_and_warns() {
        for (key, first, second, expected) in [
            ("author", "First", "Second", "First"),
            ("Author", "'First'", "\"Second\"", "First"),
            ("author", "\"First\"", "'Second'", "First"),
            ("author", "Same", "Same", "Same"),
            ("author", "''", "Second", ""),
            ("author", "\"\"", "Second", ""),
            ("author", "\"  First  \"", "Second", "  First  "),
            ("author", "0", "Second", "0"),
            ("description", "First", "Second", "First"),
            ("metadata", "First", "Second", "First"),
            ("vendor-key", "First", "Second", "First"),
            ("vendor_key", "First", "Second", "First"),
            ("author", "\n    'First'", "Second", "First"),
            ("author", "First", "\n    \"Second\"", "First"),
            ("author", "\"author: First\"", "Second", "author: First"),
            (
                "author",
                "First\n  # author: Not a field",
                "Second",
                "First",
            ),
            (
                "author",
                "|-\n    First\n    paragraph",
                "Second",
                "First\nparagraph",
            ),
            ("author", "First", ">-\n    Second\n    paragraph", "First"),
            (
                "author",
                ">\n    First\n    paragraph",
                "|\n    Second\n    paragraph",
                "First paragraph\n",
            ),
        ] {
            let lines = format!(
                "metadata:\n  {key}: {first}\n  other: Preserved\n  {key}: {second}\n  {key}: Third\n  \
                 tail: Retained\nlicense: MIT"
            );
            for newline in NEWLINES {
                let (frontmatter, logs) = read_more(&lines.replace('\n', newline));
                assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
                let mut metadata = [
                    (key, expected),
                    ("other", "Preserved"),
                    ("tail", "Retained"),
                ];
                metadata.sort_unstable();
                assert_eq!(pairs(&frontmatter), metadata);
                let line = format!(
                    "WARN SKILL.md at 'test.md' contains duplicate metadata key '{key}'; keeping the first value"
                );
                assert_eq!(logs, [line.clone(), line]);
            }
        }
    }

    #[test]
    fn test_metadata_keys_are_case_sensitive() {
        for (first, second) in [
            ("author", "Author"),
            ("Author", "author"),
            ("author", "AUTHOR"),
            ("description", "Description"),
            ("metadata", "Metadata"),
            ("vendor-key", "Vendor-Key"),
        ] {
            for newline in NEWLINES {
                let lines = format!("metadata:\n  {first}: First\n  {second}: Second");
                let (frontmatter, logs) = read_more(&lines.replace('\n', newline));
                let mut expected = [(first, "First"), (second, "Second")];
                expected.sort_unstable();
                assert_eq!(pairs(&frontmatter), expected);
                assert_eq!(logs, [""; 0]);
            }
        }
    }

    #[test]
    fn test_nested_metadata_keeps_first_value_and_unknown_fields_are_ignored() {
        let text = "---\nname: test-skill\ndescription: Read files\n\
            # description: Not a field\n\
            metadata:\n  author: First\n  author: Second\n  Description: Nested text\n  \
            \"description\": Nested quoted text\n  'metadata': Nested metadata value\n\
            vendor-option: First\nvendor-option: Second\n\
            'vendor-option': Third\n\"VENDOR-OPTION\": Fourth\n---\n\"description\": Body text";
        let frontmatter = read(text).unwrap();
        assert_eq!(frontmatter.description(), "Read files");
        let expected = [
            ("Description", "Nested text"),
            ("author", "First"),
            ("description", "Nested quoted text"),
            ("metadata", "Nested metadata value"),
        ];
        assert_eq!(pairs(&frontmatter), expected);
    }
}
