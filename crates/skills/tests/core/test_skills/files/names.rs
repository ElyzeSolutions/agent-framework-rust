//! Which files of a skill are documents or scripts, and their names.

mod test_normalize_resource_path {
    use super::super::skill::finds;

    #[tokio::test]
    async fn test_strips_dot_slash_prefix() {
        finds("./refs/doc.md", "refs/doc.md").await;
    }

    #[tokio::test]
    async fn test_replaces_backslashes() {
        finds("refs\\doc.md", "refs/doc.md").await;
    }

    #[tokio::test]
    async fn test_strips_dot_slash_and_replaces_backslashes() {
        finds(".\\refs\\doc.md", "refs/doc.md").await;
    }

    #[tokio::test]
    async fn test_no_change_for_clean_path() {
        finds("refs/doc.md", "refs/doc.md").await;
    }
}

mod test_normalize_resource_path_edge_cases {
    use super::super::skill::finds;

    #[tokio::test]
    async fn test_bare_filename() {
        finds("file.md", "file.md").await;
    }

    #[tokio::test]
    async fn test_deeply_nested_path() {
        finds("a/b/c/d.md", "a/b/c/d.md").await;
    }

    #[tokio::test]
    async fn test_mixed_separators() {
        finds("a\\b/c\\d.md", "a/b/c/d.md").await;
    }

    #[tokio::test]
    async fn test_dot_prefix_only() {
        finds("./file.md", "file.md").await;
    }
}

/// A skill `my-skill` with these files.
fn with(files: &[&str]) -> super::Disk {
    let disk = super::Disk::new();
    disk.skill("my-skill");
    for file in files {
        disk.write(&format!("my-skill/{file}"), "text");
    }
    disk
}

mod test_discover_resource_files {
    use std::sync::{Arc, Mutex};

    use super::super::*;
    use super::with;

    async fn found(files: &[&str]) -> Vec<String> {
        let skill = with(files).load_one().await;
        documents(&skill).into_iter().map(str::to_owned).collect()
    }

    async fn found_at_depth(files: &[&str], depth: usize) -> Vec<String> {
        let disk = with(files);
        let source = disk.source().with_search_depth(depth).unwrap();
        let skill = one(load(&source).await);
        documents(&skill).into_iter().map(str::to_owned).collect()
    }

    #[tokio::test]
    async fn test_discovers_md_files_in_subdirectory() {
        assert_eq!(found(&["references/FAQ.md"]).await, ["references/FAQ.md"]);
    }

    #[tokio::test]
    async fn test_discovers_files_at_root() {
        assert_eq!(found(&["data.json"]).await, ["data.json"]);
    }

    #[tokio::test]
    async fn test_excludes_skill_md_at_root() {
        assert_eq!(found(&[]).await, [""; 0]);
    }

    #[tokio::test]
    async fn test_discovers_multiple_extensions() {
        let files = [
            "references/config.yaml",
            "references/data.json",
            "references/notes.txt",
        ];
        assert_eq!(found(&files).await, files);
    }

    #[tokio::test]
    async fn test_ignores_unsupported_extensions() {
        let files = ["references/image.png", "references/binary.exe"];
        assert_eq!(found(&files).await, [""; 0]);
    }

    #[tokio::test]
    async fn test_custom_extensions() {
        let disk = with(&["references/data.json", "references/notes.txt"]);
        let source = disk.source().with_resource_extensions([".json"]);
        let skill = one(load(&source).await);
        assert_eq!(documents(&skill), ["references/data.json"]);
    }

    const DEEP: [&str; 3] = ["references/deep/hidden.md", "references/ref.md", "root.md"];

    #[tokio::test]
    async fn test_depth_1_only_discovers_root_files() {
        assert_eq!(found_at_depth(&DEEP, 1).await, ["root.md"]);
    }

    #[tokio::test]
    async fn test_depth_2_discovers_one_level_deep() {
        assert_eq!(found_at_depth(&DEEP, 2).await, DEEP[1..]);
    }

    #[tokio::test]
    async fn test_depth_3_discovers_two_levels_deep() {
        assert_eq!(found_at_depth(&DEEP, 3).await, DEEP);
    }

    #[tokio::test]
    async fn test_empty_directory() {
        let disk = with(&[]);
        fs::create_dir(disk.at("my-skill/empty")).unwrap();
        assert_eq!(documents(&disk.load_one().await), [""; 0]);
    }

    #[test]
    fn test_default_extensions_match_constant() {
        let expected = [".md", ".json", ".yaml", ".yml", ".csv", ".xml", ".txt"];
        assert_eq!(FileSkillsSource::RESOURCE_EXTENSIONS, expected);
    }

    #[tokio::test]
    async fn test_results_are_sorted() {
        assert_eq!(
            found(&["zebra.md", "alpha.md"]).await,
            ["alpha.md", "zebra.md"]
        );
    }

    #[tokio::test]
    async fn test_resource_filter_excludes_files() {
        let disk = with(&["references/keep.md", "references/exclude.md"]);
        let source = disk
            .source()
            .with_resource_filter(|_, path| !path.contains("exclude"));
        let skill = one(load(&source).await);
        assert_eq!(documents(&skill), ["references/keep.md"]);
    }

    #[tokio::test]
    async fn test_resource_filter_receives_correct_args() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let disk = with(&["data.json"]);
        let source = disk.source().with_resource_filter({
            let asked = Arc::clone(&asked);
            move |skill, path| {
                asked.lock().unwrap().push(format!("{skill}: {path}"));
                true
            }
        });
        load(&source).await;
        assert_eq!(*asked.lock().unwrap(), ["my-skill: data.json"]);
    }
}

mod test_discover_resource_files_edge_cases {
    use super::super::*;
    use super::with;

    /// Here the other spelling is in a folder: one folder cannot have both on a Mac.
    #[tokio::test]
    async fn test_excludes_skill_md_case_insensitive() {
        let disk = with(&["nested/skill.md", "other.md"]);
        assert_eq!(documents(&disk.load_one().await), ["other.md"]);
    }

    #[tokio::test]
    async fn test_skips_directories() {
        let disk = with(&[]);
        fs::create_dir(disk.at("my-skill/data.json")).unwrap();
        assert_eq!(documents(&disk.load_one().await), [""; 0]);
    }

    #[tokio::test]
    async fn test_extension_matching_is_case_insensitive() {
        assert_eq!(
            documents(&with(&["NOTES.TXT"]).load_one().await),
            ["NOTES.TXT"]
        );
    }
}

mod test_search_depth_validation {
    use super::super::*;

    #[test]
    fn test_default_search_depth() {
        assert_eq!(FileSkillsSource::SEARCH_DEPTH, 2);
    }

    #[test]
    fn test_search_depth_zero_raises() {
        let source = FileSkillsSource::new(["."]).with_search_depth(0);
        let Err(error) = source else {
            panic!("the depth 0 is accepted");
        };
        assert_eq!(error.message(), "search_depth must be >= 1, got 0");
    }

    #[test]
    fn test_search_depth_one_accepted() {
        assert!(FileSkillsSource::new(["."]).with_search_depth(1).is_ok());
    }
}

mod test_file_skills_source_search_depth_and_filters {
    use super::super::*;
    use super::with;

    #[tokio::test]
    async fn test_search_depth_controls_resource_discovery() {
        let disk = with(&["a/b/level2.md", "a/level1.md", "root.md"]);
        let all = ["a/b/level2.md", "a/level1.md", "root.md"];
        for (source, expected) in [
            (disk.source().with_search_depth(1).unwrap(), &all[2..]),
            (disk.source(), &all[1..]),
            (disk.source().with_search_depth(3).unwrap(), &all[..]),
        ] {
            assert_eq!(documents(&one(load(&source).await)), expected);
        }
    }

    #[tokio::test]
    async fn test_resource_filter_excludes_files() {
        let disk = with(&["references/keep.md", "references/secret.md"]);
        let source = disk
            .source()
            .with_resource_filter(|_, path| !path.contains("secret"));
        assert_eq!(documents(&one(load(&source).await)), ["references/keep.md"]);
    }

    #[tokio::test]
    async fn test_script_filter_excludes_files() {
        let disk = with(&["run.py", "test_run.py"]);
        let source = disk
            .source()
            .with_script_filter(|_, path| !path.starts_with("test_"));
        assert_eq!(scripts(&one(load(&source).await)), ["run.py"]);
    }

    #[tokio::test]
    async fn test_nested_skill_directory_absorbed_into_parent() {
        let disk = Disk::new();
        disk.skill("parent-skill");
        disk.skill("parent-skill/child-skill");
        disk.write("parent-skill/parent-resource.md", "parent");
        disk.write("parent-skill/child-skill/child-resource.md", "child");
        disk.write("parent-skill/child-skill/child-script.py", "print('child')");
        let source = disk.source().with_search_depth(3).unwrap();
        let skill = one(load(&source).await);
        assert_eq!(skill.frontmatter().name(), "parent-skill");
        let expected = ["child-skill/child-resource.md", "parent-resource.md"];
        assert_eq!(documents(&skill), expected);
        assert_eq!(scripts(&skill), ["child-skill/child-script.py"]);
    }
}

mod test_file_script_discovery {
    use agent_framework_core::ToolContext;

    use super::super::*;
    use super::with;

    #[tokio::test]
    async fn test_discovers_py_files_in_scripts_dir() {
        let skill = with(&["scripts/analyze.py"]).load_one().await;
        assert_eq!(scripts(&skill), ["scripts/analyze.py"]);
    }

    #[tokio::test]
    async fn test_root_py_files_discovered_by_default() {
        assert_eq!(
            scripts(&with(&["analyze.py"]).load_one().await),
            ["analyze.py"]
        );
    }

    /// The path goes to the runner, see `FileSkillScript::path`.
    #[tokio::test]
    async fn test_discovered_script_has_absolute_full_path() {
        use std::sync::{Arc, Mutex};

        let disk = with(&["scripts/generate.py"]);
        let path = Arc::new(Mutex::new(PathBuf::new()));
        let source = disk.source().with_script_runner({
            let path = Arc::clone(&path);
            move |call: agent_framework_skills::FileScriptCall| {
                call.script.path().clone_into(&mut path.lock().unwrap());
                std::future::ready(())
            }
        });
        let skill = one(load(&source).await);
        let script = skill.members().script("scripts/generate.py").unwrap();
        let run = script.run(&skill, serde_json::Value::Null, ToolContext::default());
        run.await.unwrap();
        let path = path.lock().unwrap().clone();
        assert!(path.is_absolute());
        assert_eq!(path, disk.at("my-skill/scripts/generate.py"));
    }

    #[tokio::test]
    async fn test_scripts_not_discovered_recursively() {
        let disk = with(&["scripts/top.py", "scripts/sub/nested.py"]);
        assert_eq!(scripts(&disk.load_one().await), ["scripts/top.py"]);
    }

    #[tokio::test]
    async fn test_no_scripts_when_no_py_files() {
        assert_eq!(scripts(&with(&["readme.md"]).load_one().await), [""; 0]);
    }
}

mod test_custom_script_extensions {
    use super::super::*;
    use super::with;

    #[tokio::test]
    async fn test_custom_script_extensions_via_get_skills() {
        let disk = with(&["scripts/analyze.py", "scripts/run.sh"]);
        assert_eq!(scripts(&disk.load_one().await), ["scripts/analyze.py"]);
        let shell = disk.source().with_script_extensions([".sh"]);
        assert_eq!(scripts(&one(load(&shell).await)), ["scripts/run.sh"]);
    }

    #[tokio::test]
    async fn test_multiple_script_extensions() {
        let disk = with(&["scripts/analyze.py", "scripts/run.sh", "scripts/notes.txt"]);
        let source = disk.source().with_script_extensions([".py", ".sh"]);
        let expected = ["scripts/analyze.py", "scripts/run.sh"];
        assert_eq!(scripts(&one(load(&source).await)), expected);
    }

    #[test]
    fn test_default_script_extensions_unchanged() {
        assert_eq!(FileSkillsSource::SCRIPT_EXTENSIONS, [".py"]);
    }
}
