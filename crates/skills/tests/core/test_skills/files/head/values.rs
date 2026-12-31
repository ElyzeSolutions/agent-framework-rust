//! How a value of YAML becomes a text.

mod test_try_parse_skill_document {
    use super::super::*;

    const OPTIONAL: [&str; 3] = ["license", "compatibility", "allowed-tools"];

    #[test]
    fn test_yaml_escaped_names_and_scalar_aliases() {
        let fields = r#""\u006eame": test-skill
"\x64escription": &text "Read\nfiles"
license: *text
"\U0000006detadata":
  "author": First
  "\u0061uthor": Second
  Author: Separate
  version: 1.0"#;
        for newline in NEWLINES {
            let (frontmatter, logs) = accepted_with_logs(&fields.replace('\n', newline));
            assert_eq!(frontmatter.name(), "test-skill");
            assert_eq!(frontmatter.description(), "Read\nfiles");
            assert_eq!(frontmatter.license.as_deref(), Some("Read\nfiles"));
            assert_eq!(
                pairs(&frontmatter),
                [
                    ("Author", "Separate"),
                    ("author", "First"),
                    ("version", "1.0")
                ]
            );
            assert_eq!(logs.len(), 1);
            assert!(logs[0].contains("duplicate metadata key 'author'"));
        }
    }

    #[test]
    fn test_yaml_scalar_types_remain_text() {
        for (value, expected) in [
            ("true", "true"),
            ("0123", "0123"),
            ("1.20", "1.20"),
            ("2026-01-02", "2026-01-02"),
            ("!!str null", "null"),
            (r#""\u00e9""#, "é"),
            (r#""\U0001F600""#, "😀"),
        ] {
            let frontmatter = accepted(&format!(
                "name: test-skill\ndescription: {value}\nlicense: {value}\ncompatibility: {value}\n\
                 allowed-tools: {value}\nmetadata:\n  value: {value}\n  true: boolean key\n  1: numeric key"
            ));
            assert_eq!(frontmatter.description(), expected);
            assert_eq!(frontmatter.license.as_deref(), Some(expected));
            assert_eq!(frontmatter.compatibility(), Some(expected));
            assert_eq!(frontmatter.allowed_tools.as_deref(), Some(expected));
            let metadata = [
                ("1", "numeric key"),
                ("true", "boolean key"),
                ("value", expected),
            ];
            assert_eq!(pairs(&frontmatter), metadata);
        }
    }

    #[test]
    fn test_unknown_root_values_are_not_constructed() {
        let frontmatter = accepted(
            "name: test-skill\ndescription: Read files\n\
             unknown: !!python/object/apply:builtins.str [ignored]\n\
             unknown: &recursive {self: *recursive}",
        );
        assert_eq!(frontmatter.description(), "Read files");
    }

    fn has_no_optional_field(frontmatter: &SkillFrontmatter) {
        assert_eq!(frontmatter.metadata, None);
        assert_eq!(frontmatter.license, None);
        assert_eq!(frontmatter.compatibility(), None);
        assert_eq!(frontmatter.allowed_tools, None);
    }

    #[test]
    fn test_yaml_null_optional_fields_remain_unset() {
        for value in ["", "null", "~"] {
            has_no_optional_field(&accepted(&format!(
                "name: test-skill\ndescription: Read files\nmetadata: {value}\nlicense: {value}\n\
                 compatibility: {value}\nallowed-tools: {value}"
            )));
        }
    }

    #[test]
    fn test_quoted_empty_optional_fields_remain_unset() {
        for quote in ["'", "\""] {
            let fields = "'metadata':\n'name': test-skill\n'description': Read files\n\
                          'license':\n'compatibility':\n'allowed-tools':";
            for newline in NEWLINES {
                let fields = fields.replace('\'', quote).replace('\n', newline);
                let frontmatter = accepted(&fields);
                assert_eq!(frontmatter.name(), "test-skill");
                assert_eq!(frontmatter.description(), "Read files");
                has_no_optional_field(&frontmatter);
            }
        }
    }

    #[test]
    fn test_empty_inline_value_does_not_consume_next_field() {
        for field in [
            "metadata",
            "license",
            "compatibility",
            "allowed-tools",
            "vendor-option",
        ] {
            for newline in NEWLINES {
                let fields = format!("{field}:  \nname: test-skill\ndescription: A test skill.");
                let frontmatter = accepted(&fields.replace('\n', newline));
                assert_eq!(frontmatter.name(), "test-skill");
                assert_eq!(frontmatter.description(), "A test skill.");
                has_no_optional_field(&frontmatter);
            }
        }
    }

    #[test]
    fn test_empty_optional_scalar_at_end_remains_none() {
        for field in OPTIONAL {
            for newline in NEWLINES {
                let fields = format!("name: test-skill\ndescription: Read files\n{field}:  ");
                let frontmatter = accepted(&fields.replace('\n', newline));
                assert_eq!(frontmatter.description(), "Read files");
                has_no_optional_field(&frontmatter);
            }
        }
    }

    #[test]
    fn test_empty_quoted_optional_values_are_empty_strings() {
        for value in ["''", "\"\""] {
            let frontmatter = accepted(&format!(
                "name: test-skill\ndescription: Read files\nlicense: {value}\ncompatibility: {value}\n\
                 allowed-tools: {value}"
            ));
            assert_eq!(frontmatter.license.as_deref(), Some(""));
            assert_eq!(frontmatter.compatibility(), Some(""));
            assert_eq!(frontmatter.allowed_tools.as_deref(), Some(""));
        }
    }

    #[test]
    fn test_empty_block_before_another_field_rejected() {
        for value in ["|", "|-", "|+", ">", ">-", ">+"] {
            refused(&format!(
                "name: test-skill\ndescription: {value}\n\nlicense: MIT"
            ));
        }
    }

    #[test]
    fn test_non_text_root_values_rejected() {
        for field in [
            "name",
            "description",
            "license",
            "compatibility",
            "allowed-tools",
        ] {
            for value in [
                "[First, Second]",
                "{key: value}",
                "!!null [value]",
                "!!python/name:builtins.str text",
                r#""\uD800""#,
                r#""\uDFFF""#,
                r#""\uD83D\uDE00""#,
            ] {
                let fields = [("name", "test-skill"), ("description", "Read files")];
                let others = fields.iter().filter(|(name, _)| *name != field);
                let others = others
                    .map(|(name, value)| format!("{name}: {value}\n"))
                    .collect::<Vec<_>>()
                    .concat();
                let error = refused(&format!("{others}{field}: {value}"));
                let expected = format!("invalid '{field}' value; expected a text scalar");
                assert!(error.contains(&expected), "{field}: {value}: {error}");
            }
        }
    }

    #[test]
    fn test_non_mapping_frontmatter_rejected() {
        for yaml in [
            "",
            "null",
            "[]",
            "plain text",
            "!!python/object/apply:builtins.str [text]",
        ] {
            let error = refused(yaml);
            assert!(
                error.contains("must contain a YAML frontmatter mapping"),
                "{yaml}: {error}"
            );
        }
    }

    #[test]
    fn test_invalid_yaml_rejected() {
        for line in [
            "metadata: [unterminated",
            r#"license: "\q""#,
            r#"license: "\U00110000""#,
            r#"license: "\UFFFFFFFF""#,
            "license: *missing",
            "description: \tvalue",
        ] {
            let error = refused(&format!(
                "name: test-skill\ndescription: Read files\n{line}"
            ));
            assert!(
                error.contains("invalid YAML frontmatter"),
                "{line}: {error}"
            );
        }
    }

    #[test]
    fn test_excessive_yaml_nesting_rejected() {
        let lists = "[".repeat(2000) + &"]".repeat(2000);
        let error = refused(&format!(
            "name: test-skill\ndescription: Read files\nunknown: {lists}"
        ));
        assert!(error.contains("invalid YAML frontmatter"), "{error}");
    }
}
