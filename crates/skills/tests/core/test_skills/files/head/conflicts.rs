//! A field must be there one time, in small letters.

mod test_try_parse_skill_document {
    use super::super::*;

    /// All fields with a correct value.
    const FIELDS: [(&str, &str); 6] = [
        ("name", "test-skill"),
        ("description", "Read files"),
        ("license", "MIT"),
        ("compatibility", "Any runtime"),
        ("metadata", "{author: First}"),
        ("allowed-tools", "read"),
    ];

    fn lines(without: Option<&str>) -> String {
        let fields = FIELDS.iter().filter(|(field, _)| Some(*field) != without);
        fields
            .map(|(field, value)| format!("{field}: {value}\n"))
            .collect::<Vec<_>>()
            .concat()
    }

    fn is_refused(fields: &str, expected: &str) {
        let error = refused(fields);
        assert!(error.contains(expected), "{fields}: {error}");
    }

    #[test]
    fn test_escaped_root_names_obey_validation() {
        for (field, value) in FIELDS {
            for spelling in [field.to_owned(), field.to_uppercase()] {
                let (first, rest) = spelling.split_at(1);
                let code = u32::from(first.chars().next().unwrap());
                for escaped in [
                    format!("\\x{code:02x}"),
                    format!("\\u{code:04x}"),
                    format!("\\U{code:08x}"),
                ] {
                    let fields = format!("{}\"{escaped}{rest}\": {value}", lines(None));
                    let expected = if spelling == field {
                        "duplicate frontmatter field"
                    } else {
                        "incorrectly cased frontmatter field"
                    };
                    is_refused(&fields, expected);
                }
            }
        }
    }

    #[test]
    fn test_flow_mapping_duplicate_root_rejected() {
        is_refused(
            r#"{name: test-skill, description: First, "\x64escription": Second}"#,
            "duplicate frontmatter field 'description'",
        );
    }

    #[test]
    fn test_aliased_root_key_duplicate_rejected() {
        is_refused(
            "name: test-skill\n? &key description\n: First\n? *key\n: Second",
            "duplicate frontmatter field 'description'",
        );
    }

    #[test]
    fn test_root_merge_key_rejected() {
        is_refused(
            "name: test-skill\ndescription: Read files\n<<: {description: Override}",
            "invalid frontmatter property name",
        );
    }

    #[test]
    fn test_invalid_root_property_name_rejected() {
        for key in ["[complex, key]", r#""\uD800""#, r#""\uDFFF""#] {
            is_refused(
                &format!("name: test-skill\ndescription: Read files\n? {key}\n: value"),
                "invalid frontmatter property name",
            );
        }
    }

    #[test]
    fn test_duplicate_recognized_field_rejected() {
        for (field, value) in FIELDS {
            is_refused(
                &format!("{}{field}: {value}", lines(None)),
                &format!("duplicate frontmatter field '{field}'"),
            );
        }
    }

    #[test]
    fn test_incorrectly_cased_recognized_field_rejected() {
        for (field, wrong) in [
            ("name", "Name"),
            ("description", "Description"),
            ("license", "License"),
            ("compatibility", "Compatibility"),
            ("metadata", "Metadata"),
            ("allowed-tools", "Allowed-Tools"),
        ] {
            let value = FIELDS.iter().find(|(name, _)| *name == field).unwrap().1;
            is_refused(
                &format!("{}{wrong}: {value}", lines(Some(field))),
                &format!("incorrectly cased frontmatter field '{wrong}'; expected '{field}'"),
            );
        }
    }

    #[test]
    fn test_conflicting_quoted_fields_rejected() {
        for (field, value) in FIELDS {
            for (quote, other) in [("'", "\""), ("\"", "'")] {
                let quoted = format!("{quote}{field}{quote}: {value}");
                let duplicate = format!("duplicate frontmatter field '{field}'");
                let upper = field.to_uppercase();
                let wrong =
                    format!("incorrectly cased frontmatter field '{upper}'; expected '{field}'");
                for (declaration, expected) in [
                    (format!("{quote}{upper}{quote}: {value}"), &wrong),
                    (format!("{quoted}\n{field}: {value}"), &duplicate),
                    (format!("{field}: {value}\n{quoted}"), &duplicate),
                    (format!("{quoted}\n{quoted}"), &duplicate),
                    (
                        format!("{quoted}\n{other}{field}{other}: {value}"),
                        &duplicate,
                    ),
                    (
                        format!("{quote}{field}{quote}:\n{field}: {value}"),
                        &duplicate,
                    ),
                    (
                        format!("{field}: {value}\n{quote}{field}{quote}:"),
                        &duplicate,
                    ),
                ] {
                    let fields = format!("{}{declaration}", lines(Some(field)));
                    for newline in NEWLINES {
                        is_refused(&fields.replace('\n', newline), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn test_empty_inline_value_does_not_bypass_key_validation() {
        for fields in [
            "name:",
            "description:",
            "metadata:\nmetadata:",
            "license:\nlicense: MIT",
            "license: MIT\nlicense:",
            "compatibility:\ncompatibility: Any runtime",
            "allowed-tools:\nallowed-tools: read",
            "Metadata:",
            "allowed-tools: read\nALLOWED-TOOLS:",
        ] {
            for newline in NEWLINES {
                let fields = format!("{fields}\nname: test-skill\ndescription: A test skill.");
                is_refused(&fields.replace('\n', newline), "frontmatter field");
            }
        }
    }

    #[test]
    fn test_duplicate_and_cased_fields_across_scalar_formats() {
        let forms = |word: &str| {
            [
                word.to_owned(),
                format!("'{word}'"),
                format!("\"{word}\""),
                format!("|-\n  {word}"),
                format!(">-\n  {word}"),
            ]
        };
        for first in forms("First") {
            for second in forms("Second") {
                for key in ["description", "Description", "DESCRIPTION"] {
                    let expected = if key == "description" {
                        "duplicate frontmatter field 'description'".to_owned()
                    } else {
                        format!(
                            "incorrectly cased frontmatter field '{key}'; expected 'description'"
                        )
                    };
                    is_refused(
                        &format!(
                            "name: test-skill\ndescription: {first}\n{key}: {second}\nlicense: MIT"
                        ),
                        &expected,
                    );
                }
            }
        }
    }
}
