//! Which folders are skills.

mod test_discover_and_load_skills {
    use std::collections::BTreeMap;

    use agent_framework_skills::{FileSkillsSource, Skill};

    use super::super::super::support::content;
    use super::super::*;

    const NEWLINES: [&str; 2] = ["\n", "\r\n"];

    /// Loads one skill with these lines of YAML.
    fn load_yaml(yaml: &str) -> (Vec<FileSkill>, Vec<String>) {
        let disk = Disk::new();
        disk.write("test-skill/SKILL.md", &format!("---\n{yaml}\n---\nBody."));
        load_with_logs(&disk.source())
    }

    fn metadata(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        let pairs = pairs.iter();
        pairs
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn test_file_yaml_decoding_and_validation() {
        let good = "\"\\x64escription\": \"Read\\nfiles\"\n\
                    metadata: {author: First, \"\\u0061uthor\": Ignored, invalid: [item]}";
        let (skills, logs) = load_yaml(&format!("name: test-skill\n{good}"));
        let skill = one(skills);
        assert_eq!(skill.frontmatter().description(), "Read\nfiles");
        assert_eq!(
            skill.frontmatter().metadata,
            Some(metadata(&[("author", "First")]))
        );
        assert_eq!(logs.len(), 2);
        assert!(logs.iter().all(|line| line.starts_with("WARN")));

        for bad in [
            "description: Read files\n\"\\x64escription\": Second",
            "\"\\x44escription\": Read files",
            "description: Read files\nmetadata: [unterminated",
            r#"description: "\U00110000""#,
            r#"description: "\UFFFFFFFF""#,
            r#"description: "\uD800""#,
            r#"description: "\uDFFF""#,
        ] {
            let (skills, logs) = load_yaml(&format!("name: test-skill\n{bad}"));
            assert!(skills.is_empty(), "{bad}");
            assert!(logs.iter().any(|line| line.starts_with("ERROR")), "{bad}");
        }
    }

    #[test]
    fn test_yaml_scalar_formats() {
        for (value, expected) in [
            ("Read files", "Read files"),
            ("'Read files'", "Read files"),
            ("\"Read files\"", "Read files"),
            ("\"  Read files  \"", "  Read files  "),
            ("\"Use #tags: safely\"", "Use #tags: safely"),
            ("\"Use 'quotes' safely\"", "Use 'quotes' safely"),
            ("'Use \"quotes\" safely'", "Use \"quotes\" safely"),
            ("\"| not a block\"", "| not a block"),
            ("\n  Read files", "Read files"),
            ("\n\n  'Read files'", "Read files"),
            ("\n  >-\n    Read\n    files", "Read files"),
            ("|\n  Read\n  files", "Read\nfiles\n"),
            ("|-\n  Read\n  files", "Read\nfiles"),
            ("|+\n  Read\n  files", "Read\nfiles\n"),
            (">\n  Read\n  files", "Read files\n"),
            (">-\n  Read\n  files", "Read files"),
            (">+\n  Read\n  files", "Read files\n"),
            ("|-\n\n  Read\n  files", "\nRead\nfiles"),
            ("|-\n  Read\n\n  files", "Read\n\nfiles"),
            (
                "|-\n  Read\n    indented\n  files",
                "Read\n  indented\nfiles",
            ),
            (
                "|-\n  description: text\n  Description: text",
                "description: text\nDescription: text",
            ),
            (
                "|-\n  \"description\": text\n  'allowed-tools': text",
                "\"description\": text\n'allowed-tools': text",
            ),
            ("Read files # comment", "Read files"),
            ("\"Read\\nfiles\"", "Read\nfiles"),
            ("Read\n  files", "Read files"),
            ("|2-\n  Read\n  files", "Read\nfiles"),
            (">2-\n  Read\n  files", "Read files"),
        ] {
            for quote in ["", "'", "\""] {
                for double in ["", "\n  author: Ignored"] {
                    let field = |name: &str| format!("{quote}{name}{quote}");
                    let fields = format!(
                        "{}: test-skill\n{}: {value}\n{}: 'MIT'\n{}: Any runtime\n{}: read",
                        field("name"),
                        field("description"),
                        field("license"),
                        field("compatibility"),
                        field("allowed-tools"),
                    );
                    let extra = format!("{}:\n  author: test{double}", field("metadata"));
                    for yaml in [format!("{extra}\n{fields}"), format!("{fields}\n{extra}")] {
                        for newline in NEWLINES {
                            let (skills, _) = load_yaml(&yaml.replace('\n', newline));
                            let skill = one(skills);
                            let frontmatter = skill.frontmatter();
                            assert_eq!(frontmatter.description(), expected, "{yaml}");
                            assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
                            assert_eq!(frontmatter.compatibility(), Some("Any runtime"));
                            assert_eq!(frontmatter.allowed_tools.as_deref(), Some("read"));
                            assert_eq!(frontmatter.metadata, Some(metadata(&[("author", "test")])));
                        }
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn test_yaml_metadata_scalar_formats() {
        for (value, expected) in [
            ("First", "First"),
            ("'First'", "First"),
            ("\"First\"", "First"),
            ("\"  First  \"", "  First  "),
            ("\"Use #tags: safely\"", "Use #tags: safely"),
            ("\"Use 'quotes' safely\"", "Use 'quotes' safely"),
            ("'Use \"quotes\" safely'", "Use \"quotes\" safely"),
            ("''", ""),
            ("\"\"", ""),
            ("\"\\n\"", "\n"),
            ("'It''s fine'", "It's fine"),
            ("\n    First", "First"),
            ("\n    'First'", "First"),
            ("\n    \"First\"", "First"),
            ("First\n    Second", "First Second"),
            ("\"First\n    Second\"", "First Second"),
            ("'First\n    Second'", "First Second"),
            ("|\n    First\n    Second", "First\nSecond\n"),
            ("|-\n    First\n    Second", "First\nSecond"),
            ("|+\n    First\n    Second", "First\nSecond\n"),
            (">\n    First\n    Second", "First Second\n"),
            (">-\n    First\n    Second", "First Second"),
            (">+\n    First\n    Second", "First Second\n"),
            ("\n    |-\n      First\n      Second", "First\nSecond"),
        ] {
            let yaml = format!(
                "name: test-skill\ndescription: Read files\nmetadata:\n  author: {value}\n  version: '1.0'\nlicense: MIT"
            );
            for newline in NEWLINES {
                let disk = Disk::new();
                let text = format!("---\n{yaml}\n---\nBody.").replace('\n', newline);
                disk.write("test-skill/SKILL.md", &text);
                let skill = disk.load_one().await;
                let frontmatter = skill.frontmatter();
                assert_eq!(frontmatter.description(), "Read files");
                assert_eq!(frontmatter.license.as_deref(), Some("MIT"));
                let expected = Some(metadata(&[("author", expected), ("version", "1.0")]));
                assert_eq!(frontmatter.metadata, expected, "{yaml}");
                assert!(content(&skill).await.contains("Body."));
            }
        }
    }

    #[tokio::test]
    async fn test_discovers_valid_skill() {
        let disk = Disk::new();
        disk.skill("my-skill");
        assert_eq!(skill_names(&disk.load().await), ["my-skill"]);
    }

    #[test]
    fn test_conflicting_quoted_root_field_prevents_discovery() {
        for fields in [
            "allowed-tools: read\n\"allowed-tools\": other",
            "'allowed-tools': other\nallowed-tools: read",
            "\"Description\": Other text",
            "metadata:\n  author: First\n'metadata':\n  author: Second",
        ] {
            let yaml = format!("name: test-skill\ndescription: Read files\n{fields}");
            for newline in NEWLINES {
                let (skills, _) = load_yaml(&yaml.replace('\n', newline));
                assert!(skills.is_empty(), "{fields}");
            }
        }
    }

    #[test]
    fn test_duplicate_metadata_does_not_prevent_discovery() {
        let yaml = "name: test-skill\ndescription: Read files\nmetadata:\n  author: First\n  Author: Separate\n  \
                    author: Ignored\n  version: '1.0'";
        for newline in NEWLINES {
            let (skills, logs) = load_yaml(&yaml.replace('\n', newline));
            let expected = [
                ("author", "First"),
                ("Author", "Separate"),
                ("version", "1.0"),
            ];
            assert_eq!(
                one(skills).frontmatter().metadata,
                Some(metadata(&expected))
            );
            assert_eq!(logs.len(), 1);
            assert!(logs[0].starts_with("WARN"));
            assert!(logs[0].contains("duplicate metadata key 'author'; keeping the first value"));
        }
    }

    #[tokio::test]
    async fn test_discovers_nested_skills() {
        let disk = Disk::new();
        disk.skill("skills/skill-a");
        disk.skill("skills/skill-b");
        assert_eq!(skill_names(&disk.load().await), ["skill-a", "skill-b"]);
    }

    #[tokio::test]
    async fn test_skips_invalid_skill() {
        let disk = Disk::new();
        disk.write("bad-skill/SKILL.md", "No frontmatter here.");
        assert!(disk.load().await.is_empty());
    }

    #[test]
    fn test_skips_skill_with_name_directory_mismatch() {
        let disk = Disk::new();
        let text = "---\nname: actual-skill-name\ndescription: A skill.\n---\nBody.";
        disk.write("wrong-dir-name/SKILL.md", text);
        let (skills, logs) = load_with_logs(&disk.source());
        assert!(skills.is_empty());
        let expected =
            "name 'actual-skill-name' that does not match the directory name 'wrong-dir-name'";
        assert!(logs[0].contains(expected), "{logs:?}");
    }

    #[tokio::test]
    async fn test_deduplicates_skill_names() {
        let disk = Disk::new();
        disk.skill_with("dir1/my-skill", "First.", "First");
        disk.skill_with("dir2/my-skill", "Second.", "Second");
        let source = FileSkillsSource::new([disk.at("dir1"), disk.at("dir2")]);
        let skill = one(load(&source).await);
        assert!(content(&skill).await.contains("First"));
    }

    #[tokio::test]
    async fn test_empty_directory() {
        assert!(Disk::new().load().await.is_empty());
    }

    #[tokio::test]
    async fn test_nonexistent_directory() {
        let source = FileSkillsSource::new(["/nonexistent/path"]);
        assert!(load(&source).await.is_empty());
    }

    #[tokio::test]
    async fn test_multiple_paths() {
        let disk = Disk::new();
        disk.skill("dir1/skill-a");
        disk.skill("dir2/skill-b");
        let source = FileSkillsSource::new([disk.at("dir1"), disk.at("dir2")]);
        assert_eq!(load(&source).await.len(), 2);
    }

    #[tokio::test]
    async fn test_depth_limit() {
        let disk = Disk::new();
        disk.skill("level1/level2/deep-skill");
        assert!(disk.load().await.is_empty());
    }

    #[tokio::test]
    async fn test_skill_with_resources() {
        let disk = Disk::new();
        disk.skill("my-skill");
        disk.write("my-skill/references/FAQ.md", "FAQ content");
        assert_eq!(documents(&disk.load_one().await), ["references/FAQ.md"]);
    }

    #[tokio::test]
    async fn test_skill_discovers_all_resource_files() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A test skill.", "No links here.");
        disk.write("my-skill/references/data.json", r#"{"key": "val"}"#);
        disk.write("my-skill/assets/doc.md", "doc content");
        let expected = ["assets/doc.md", "references/data.json"];
        assert_eq!(documents(&disk.load_one().await), expected);
    }
}

mod test_discover_skill_directories {
    use super::super::*;

    #[tokio::test]
    async fn test_finds_skill_at_root() {
        let disk = Disk::new();
        let folder = disk.skill("my-skill");
        let source = FileSkillsSource::new([&folder]);
        assert_eq!(one(load(&source).await).path(), folder);
    }

    #[tokio::test]
    async fn test_finds_nested_skill() {
        let disk = Disk::new();
        let folder = disk.skill("sub");
        assert_eq!(disk.load_one().await.path(), folder);
    }

    #[tokio::test]
    async fn test_stops_searching_below_skill_boundary() {
        let disk = Disk::new();
        let folder = disk.skill("parent-skill");
        disk.skill("parent-skill/nested-skill");
        assert_eq!(disk.load_one().await.path(), folder);
    }

    #[tokio::test]
    async fn test_skips_empty_path_string() {
        assert!(load(&FileSkillsSource::new(["", "   "])).await.is_empty());
    }

    #[tokio::test]
    async fn test_skips_nonexistent_path() {
        let source = FileSkillsSource::new(["/nonexistent/does/not/exist"]);
        assert!(load(&source).await.is_empty());
    }

    #[tokio::test]
    async fn test_depth_limit_excludes_deep_skill() {
        let disk = Disk::new();
        disk.skill("l1/l2/l3");
        assert!(disk.load().await.is_empty());
    }

    #[tokio::test]
    async fn test_depth_limit_includes_at_boundary() {
        let disk = Disk::new();
        disk.skill("l1/l2");
        assert_eq!(skill_names(&disk.load().await), ["l2"]);
    }
}

mod test_discover_file_skills_edge_cases {
    use super::super::*;

    #[tokio::test]
    async fn test_empty_paths_returns_empty() {
        let source = FileSkillsSource::new(Vec::<PathBuf>::new());
        assert!(load(&source).await.is_empty());
    }

    #[tokio::test]
    async fn test_accepts_path_object() {
        let disk = Disk::new();
        disk.skill("my-skill");
        let source = FileSkillsSource::new([disk.path()]);
        assert_eq!(skill_names(&load(&source).await), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_accepts_single_string_path() {
        let disk = Disk::new();
        disk.skill("my-skill");
        let source = FileSkillsSource::new([disk.path().to_str().unwrap()]);
        assert_eq!(skill_names(&load(&source).await), ["my-skill"]);
    }
}

mod test_read_and_parse_skill_file {
    use super::super::super::support::content;
    use super::super::*;

    #[tokio::test]
    async fn test_valid_file() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A skill.", "Body.");
        let skill = disk.load_one().await;
        assert_eq!(skill.frontmatter().name(), "my-skill");
        assert_eq!(skill.frontmatter().description(), "A skill.");
        assert!(content(&skill).await.contains("Body."));
    }

    #[tokio::test]
    async fn test_missing_skill_md_returns_none() {
        let disk = Disk::new();
        disk.write("no-skill/guide.md", "text");
        assert!(disk.load().await.is_empty());
    }

    #[tokio::test]
    async fn test_invalid_frontmatter_returns_none() {
        let disk = Disk::new();
        disk.write("bad-skill/SKILL.md", "No frontmatter at all.");
        disk.skill("good-skill");
        assert_eq!(skill_names(&disk.load().await), ["good-skill"]);
    }

    #[tokio::test]
    async fn test_name_directory_mismatch_returns_none() {
        let disk = Disk::new();
        let text = "---\nname: actual-skill-name\ndescription: A skill.\n---\nBody.";
        disk.write("wrong-dir-name/SKILL.md", text);
        assert!(disk.load().await.is_empty());
    }
}
