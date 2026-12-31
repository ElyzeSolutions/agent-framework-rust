//! A provider for folders: the same prompt, tools and error texts as for skills in code.

use agent_framework_core::ContextProvider;
use agent_framework_skills::{FileSkillsSource, SkillsProvider};

use super::super::support::{Output, Ready, ready, said};
use super::{Disk, absolute};

fn provider(disk: &Disk) -> SkillsProvider {
    SkillsProvider::from_files(disk.source())
}

async fn start(disk: &Disk) -> Ready {
    ready(&provider(disk)).await
}

/// A disk with the skill `my-skill` and these files.
fn with(files: &[&str]) -> Disk {
    let disk = Disk::new();
    disk.skill("my-skill");
    for file in files {
        disk.write(&format!("my-skill/{file}"), "FAQ content");
    }
    disk
}

fn is_error(output: Output) -> String {
    let text = said(output);
    assert!(text.starts_with("Error:"), "{text}");
    text
}

mod test_skills_provider {
    use super::*;

    #[test]
    fn test_default_source_id() {
        assert_eq!(provider(&Disk::new()).id(), "agent_skills");
    }

    #[test]
    fn test_custom_source_id() {
        assert_eq!(provider(&Disk::new()).with_id("custom").id(), "custom");
    }

    #[tokio::test]
    async fn test_accepts_single_path_string() {
        let disk = with(&[]);
        let files = FileSkillsSource::new([disk.path().to_str().unwrap()]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert_eq!(ready.skills(), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_accepts_sequence_of_paths() {
        let disk = Disk::new();
        disk.skill("dir1/skill-a");
        disk.skill("dir2/skill-b");
        let files = FileSkillsSource::new([disk.at("dir1"), disk.at("dir2")]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert_eq!(ready.skills(), ["skill-a", "skill-b"]);
    }

    #[tokio::test]
    async fn test_before_run_with_skills() {
        let ready = start(&with(&[])).await;
        assert!(ready.prompt().contains("my-skill"));
        let expected = ["load_skill", "read_skill_resource", "run_skill_script"];
        assert_eq!(ready.tool_names(), expected);
    }

    #[tokio::test]
    async fn test_before_run_without_skills() {
        let ready = start(&Disk::new()).await;
        assert_eq!(ready.prompt, None);
        assert!(ready.tools.is_empty());
    }

    #[tokio::test]
    async fn test_load_skill_returns_body() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A test skill.", "Skill body content.");
        let text = said(start(&disk).await.load("my-skill").await);
        assert!(text.contains("Skill body content."));
    }

    #[tokio::test]
    async fn test_load_skill_preserves_file_skill_content() {
        let disk = Disk::new();
        let body = "See [doc](references/FAQ.md).";
        disk.skill_with("my-skill", "A test skill.", body);
        disk.write("my-skill/references/FAQ.md", "FAQ content");
        assert!(said(start(&disk).await.load("my-skill").await).contains(body));
    }

    #[tokio::test]
    async fn test_load_skill_unknown_returns_error() {
        is_error(start(&with(&[])).await.load("nonexistent").await);
    }

    #[tokio::test]
    async fn test_load_skill_empty_name_returns_error() {
        is_error(start(&with(&[])).await.load("").await);
    }

    #[tokio::test]
    async fn test_read_skill_resource_returns_content() {
        let disk = with(&["references/FAQ.md"]);
        let ready = start(&disk).await;
        let output = ready.read("my-skill", "references/FAQ.md").await;
        assert_eq!(said(output), "FAQ content");
    }

    #[tokio::test]
    async fn test_read_skill_resource_unknown_skill_returns_error() {
        is_error(start(&with(&[])).await.read("nonexistent", "file.md").await);
    }

    #[tokio::test]
    async fn test_read_skill_resource_empty_name_returns_error() {
        is_error(start(&with(&[])).await.read("my-skill", "").await);
    }

    #[tokio::test]
    async fn test_read_skill_resource_unknown_resource_returns_error() {
        let ready = start(&with(&[])).await;
        is_error(ready.read("my-skill", "nonexistent.md").await);
    }

    #[tokio::test]
    async fn test_skills_sorted_in_prompt() {
        let disk = Disk::new();
        disk.skill("skills/zebra");
        disk.skill("skills/alpha");
        assert_eq!(start(&disk).await.skills(), ["alpha", "zebra"]);
    }

    #[tokio::test]
    async fn test_xml_escaping_in_prompt() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "Uses <tags> & stuff", "Body");
        let ready = start(&disk).await;
        assert!(ready.prompt().contains("Uses &lt;tags&gt; &amp; stuff"));
    }
}

mod test_skills_provider_edge_cases {
    use super::*;

    #[tokio::test]
    async fn test_accepts_path_object() {
        let disk = with(&[]);
        let files = FileSkillsSource::new([disk.path()]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert_eq!(ready.skills(), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_load_skill_whitespace_name_returns_error() {
        let text = is_error(start(&with(&[])).await.load("   ").await);
        assert!(text.contains("empty"), "{text}");
    }
}

mod test_skills_provider_code_skill {
    use super::*;

    #[tokio::test]
    async fn test_custom_resource_extensions() {
        let disk = with(&["references/data.json", "references/notes.txt"]);
        let files = disk.source().with_resource_extensions([".json"]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        let text = said(ready.load("my-skill").await);
        assert!(text.contains("references/data.json"));
        assert!(!text.contains("references/notes.txt"));
    }
}

mod test_load_skill_formatting {
    use super::*;

    #[tokio::test]
    async fn test_file_skill_returns_raw_content() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A test skill.", "Do the thing.");
        let text = said(start(&disk).await.load("my-skill").await);
        assert!(text.contains("Do the thing."));
        assert!(!text.contains("<name>"));
        assert!(!text.contains("<instructions>"));
    }
}

mod test_file_skills_source_search_depth_and_filters {
    use super::*;

    #[tokio::test]
    async fn test_from_paths_passes_search_depth() {
        let disk = with(&["root.md", "sub/nested.md"]);
        let files = disk.source().with_search_depth(1).unwrap();
        let ready = ready(&SkillsProvider::from_files(files)).await;
        let text = said(ready.load("my-skill").await);
        assert!(text.contains("root.md"));
        assert!(!text.contains("nested.md"));
    }

    #[tokio::test]
    async fn test_from_paths_passes_resource_filter() {
        let disk = with(&["keep.md", "drop.md"]);
        let files = disk
            .source()
            .with_resource_filter(|_, path| path == "keep.md");
        let ready = ready(&SkillsProvider::from_files(files)).await;
        let text = said(ready.load("my-skill").await);
        assert!(text.contains("keep.md"));
        assert!(!text.contains("drop.md"));
    }
}

mod test_custom_script_extensions {
    use super::*;

    #[tokio::test]
    async fn test_custom_script_extensions_via_provider() {
        let disk = with(&["scripts/analyze.py", "scripts/run.sh"]);
        let files = disk.source().with_script_extensions([".sh"]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        let text = said(ready.load("my-skill").await);
        assert!(text.contains("scripts/run.sh"));
        assert!(!text.contains("scripts/analyze.py"));
    }
}

mod test_skills_provider_factories {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_core::{BoxFuture, types::Content};
    use agent_framework_skills::{FileScriptCall, FileSkillScript, SkillScript, SkillScriptRunner};
    use serde_json::{Value, json};

    use super::super::super::support::{failed, my_skill, ready_with, says};
    use super::*;

    /// The answer of the script `scripts/run.py` with this runner.
    async fn runs(runner: impl SkillScriptRunner + 'static, arguments: Value) -> String {
        let disk = with(&["scripts/run.py"]);
        let files = disk.source().with_script_runner(runner);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert!(ready.tool_names().contains(&"run_skill_script"));
        said(ready.run("my-skill", "scripts/run.py", arguments).await)
    }

    #[tokio::test]
    async fn test_file_skills_with_custom_runner() {
        struct CustomRunner;

        impl SkillScriptRunner for CustomRunner {
            fn run(&self, _: FileScriptCall) -> BoxFuture<'_, Output> {
                Box::pin(async { Ok(vec![Content::text("custom result")]) })
            }
        }

        assert_eq!(runs(CustomRunner, Value::Null).await, "custom result");
    }

    #[tokio::test]
    async fn test_file_skills_with_sync_runner() {
        let runner = |_: FileScriptCall| std::future::ready("sync result");
        assert_eq!(runs(runner, Value::Null).await, "sync result");
    }

    #[tokio::test]
    async fn test_file_script_with_sync_runner_executes() {
        let runner = |call: FileScriptCall| {
            let text = format!("sync: {} args={}", call.script.name(), call.arguments);
            std::future::ready(text)
        };
        let text = runs(runner, json!({"key": "val"})).await;
        assert_eq!(text, r#"sync: scripts/run.py args={"key":"val"}"#);
    }

    #[tokio::test]
    async fn test_file_skills_with_callback_runner() {
        assert_eq!(
            runs(async |_: FileScriptCall| "done", Value::Null).await,
            "done"
        );
    }

    #[tokio::test]
    async fn test_file_scripts_without_runner_no_error_at_init() {
        let ready = start(&with(&["scripts/run.py"])).await;
        let error = failed(ready.run("my-skill", "scripts/run.py", Value::Null).await);
        assert!(error.message().contains("requires a runner"));
    }

    /// A skill in code can hold a script in a file, but the script does not run.
    async fn needs_a_file_skill(name: &str) {
        let script = FileSkillScript::new(name, absolute("/skills/test/scripts/s1.py")).unwrap();
        let skill = my_skill().with_script(says("code-s", "ok"));
        let skill = skill.and_then(|skill| skill.with_script(script)).unwrap();
        let ready = ready_with(skill).await;
        assert_eq!(
            said(ready.run("my-skill", "code-s", Value::Null).await),
            "ok"
        );
        let error = failed(ready.run("my-skill", name, Value::Null).await);
        assert_eq!(error.kind(), ErrorKind::InvalidType);
        assert!(error.message().contains("requires a FileSkill"));
    }

    #[tokio::test]
    async fn test_file_script_error_without_runner() {
        needs_a_file_skill("file-s").await;
    }

    #[tokio::test]
    async fn test_script_with_path_errors_without_runner() {
        needs_a_file_skill("path-s").await;
    }

    #[tokio::test]
    async fn test_from_paths_forwards_disable_approval_flags() {
        let disk = with(&[]);
        let provider = provider(&disk)
            .load_without_approval()
            .run_without_approval();
        let ready = ready(&provider).await;
        let asks = ready
            .tools
            .iter()
            .map(|tool| (tool.name(), tool.spec().needs_approval));
        let expected = [
            ("load_skill", false),
            ("read_skill_resource", true),
            ("run_skill_script", false),
        ];
        assert_eq!(asks.collect::<Vec<_>>(), expected);
    }
}

mod test_skills_provider_factory_methods {
    use super::*;

    #[test]
    fn test_from_paths_creates_provider() {
        assert_eq!(provider(&Disk::new()).id(), "agent_skills");
    }

    #[tokio::test]
    async fn test_from_paths_discovers_skills() {
        assert_eq!(start(&with(&[])).await.skills(), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_from_paths_accepts_multiple_paths() {
        let disk = Disk::new();
        disk.skill("dir1/skill-a");
        disk.skill("dir2/skill-b");
        let files = FileSkillsSource::new([disk.at("dir1"), disk.at("dir2")]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert_eq!(ready.skills().len(), 2);
    }

    #[test]
    fn test_from_paths_custom_source_id() {
        assert_eq!(provider(&Disk::new()).with_id("custom").id(), "custom");
    }

    #[tokio::test]
    async fn test_from_paths_with_resource_extensions() {
        let disk = with(&["notes.md"]);
        let files = disk.source().with_resource_extensions([".json"]);
        let ready = ready(&SkillsProvider::from_files(files)).await;
        assert!(said(ready.load("my-skill").await).contains("<available_resources />"));
    }
}
