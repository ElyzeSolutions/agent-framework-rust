//! `AgentSkillFrontmatterParserTests`: the head of a `SKILL.md`.

use agent_framework_core::types::Result;
use agent_framework_skills::{Skill, SkillFrontmatter};

use crate::disk::{Disk, one, shown};

fn parse(document: &str) -> Result<SkillFrontmatter> {
    SkillFrontmatter::from_document(document, "test-skill/SKILL.md")
}

/// The one error in the log about a file with this text.
fn error_of(document: &str) -> String {
    let disk = Disk::new();
    let file = disk.write("test-skill/SKILL.md", document);
    let error = disk.refused();
    assert!(error.contains(&shown(&file)), "{error}");
    error
}

#[test]
fn try_parse_missing_frontmatter_returns_false_and_logs_error() {
    for document in [
        "",
        "No frontmatter here.",
        "Prefix.\n---\nname: test-skill\ndescription: Read files\n---\nBody.",
        "---\nname: test-skill\ndescription: Read files\nBody.",
    ] {
        let error = error_of(document);
        let expected = "does not contain valid YAML frontmatter";
        assert!(error.contains(expected), "{document}: {error}");
    }
}

#[test]
fn try_parse_invalid_required_field_returns_false_and_logs_error() {
    for (fields, expected) in [
        ("description: Read files", "is missing a name."),
        ("name: test-skill", "is missing a description."),
        ("name:\ndescription: Read files", "is missing a name."),
        (
            "name: test-skill\ndescription:",
            "is missing a description.",
        ),
        (
            "name: BadName\ndescription: Read files",
            "Invalid skill name 'BadName'",
        ),
        (
            "name: -leading-hyphen\ndescription: Read files",
            "Invalid skill name '-leading-hyphen'",
        ),
        (
            "name: trailing-hyphen-\ndescription: Read files",
            "Invalid skill name 'trailing-hyphen-'",
        ),
        (
            "name: has spaces\ndescription: Read files",
            "Invalid skill name 'has spaces'",
        ),
        (
            "name: consecutive--hyphens\ndescription: Read files",
            "Invalid skill name 'consecutive--hyphens'",
        ),
    ] {
        let error = error_of(&format!("---\n{fields}\n---\nBody."));
        assert!(error.contains(expected), "{fields}: {error}");
    }
}

#[test]
fn try_parse_block_scalar_chomping_preserves_expected_newlines() {
    for (style, text) in [('|', "Read\nfiles"), ('>', "Read files")] {
        for sign in ["", "-", "+"] {
            for blank_lines in 0..=2 {
                let end = match sign {
                    "-" => String::new(),
                    "+" => "\n".repeat(blank_lines + 1),
                    _ => "\n".to_owned(),
                };
                let blank = "\n".repeat(blank_lines);
                for license in [None, Some("MIT")] {
                    let next = license.map_or("", |_| "license: MIT\n");
                    let document = format!(
                        "---\nname: test-skill\ndescription: {style}{sign}\n  Read\n  files\n{blank}{next}---\nBody."
                    );
                    for document in [document.replace('\n', "\r\n"), document] {
                        let frontmatter = parse(&document).unwrap();
                        assert_eq!(
                            frontmatter.description(),
                            format!("{text}{end}"),
                            "{document:?}"
                        );
                        assert_eq!(frontmatter.license.as_deref(), license);
                    }
                }
            }
        }
    }
}

#[test]
fn try_parse_block_scalar_chomping_with_indentation_indicator_preserves_expected_newlines() {
    for (sign, expected) in [
        ("|2", "Read files\n"),
        (">2", "Read files\n"),
        ("|2-", "Read files"),
        (">2-", "Read files"),
        ("|-2", "Read files"),
        (">-2", "Read files"),
        ("|2+", "Read files\n\n"),
        (">2+", "Read files\n\n"),
        ("|+2", "Read files\n\n"),
        (">+2", "Read files\n\n"),
    ] {
        let document =
            format!("---\nname: test-skill\ndescription: {sign}\n  Read files\n\n---\nBody.");
        assert_eq!(parse(&document).unwrap().description(), expected, "{sign}");
    }
}

#[test]
fn try_parse_blank_optional_block_scalar_preserves_chomping() {
    for (sign, expected) in [
        ("|", ""),
        ("|-", ""),
        ("|+", "\n\n"),
        (">", ""),
        (">-", ""),
        (">+", "\n\n"),
    ] {
        let document = format!(
            "---\nname: test-skill\ndescription: Read files\nlicense: {sign}\n\n\n---\nBody."
        );
        let license = parse(&document).unwrap().license;
        assert_eq!(license.as_deref(), Some(expected), "{sign}");
    }
}

#[test]
fn try_parse_clipped_description_validates_length_including_newline() {
    let of_length = |length: usize| {
        let text = "a".repeat(length);
        parse(&format!(
            "---\nname: test-skill\ndescription: |\n  {text}\n---\nBody."
        ))
    };
    let longest = of_length(1023).unwrap();
    assert_eq!(longest.description().len(), 1024);
    assert!(longest.description().ends_with('\n'));
    assert!(of_length(1024).is_err());
}

#[test]
fn try_parse_compatibility_length_validates_before_constructing_frontmatter() {
    let document = |text: &str| {
        format!("---\nname: test-skill\ndescription: Read files\ncompatibility: {text}\n---\nBody.")
    };
    let longest = "a".repeat(500);
    let disk = Disk::new();
    disk.write("test-skill/SKILL.md", &document(&longest));
    let (skills, logs) = disk.load_with_logs();
    let skill = one(skills);
    assert_eq!(skill.frontmatter().compatibility(), Some(longest.as_str()));
    assert!(!logs.iter().any(|line| line.starts_with("ERROR")));
    let error = error_of(&document(&"a".repeat(501)));
    assert!(error.contains("Skill compatibility must be 500 characters or fewer."));
}
