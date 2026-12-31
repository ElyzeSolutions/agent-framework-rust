//! Folders together with other sources, and with a cache.

use std::sync::Arc;

use agent_framework_skills::{
    AggregatingSkillsSource, DeduplicatingSkillsSource, FileSkillsSource, FilteringSkillsSource,
    InMemorySkillsSource, InlineSkill, Skill, SkillsProvider, SkillsSource,
};

use super::super::files::Disk;
use super::super::support::{asks, ready, said, skill};
use super::names;

/// The folder first, then these skills. The first skill with a name wins.
fn join(disk: &Disk, skills: Vec<InlineSkill>) -> impl SkillsSource + use<> {
    DeduplicatingSkillsSource::new(
        AggregatingSkillsSource::new()
            .with(disk.source())
            .with(InMemorySkillsSource::new(skills)),
    )
}

fn with_skill(name: &str) -> Disk {
    let disk = Disk::new();
    disk.skill(name);
    disk
}

async fn skills_of(source: &impl SkillsSource) -> Vec<Arc<dyn Skill>> {
    source.skills(&asks("test-agent")).await.unwrap()
}

mod test_skills_provider_code_skill {
    use super::*;

    #[tokio::test]
    async fn test_combined_file_and_code_skill() {
        let disk = with_skill("file-skill");
        let source = join(&disk, vec![skill("prog-skill", "Code-defined.", "Body")]);
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.skills(), ["file-skill", "prog-skill"]);
    }

    #[tokio::test]
    async fn test_duplicate_name_file_wins() {
        let disk = Disk::new();
        disk.skill_with("my-skill", "A test skill.", "File version");
        let source = join(
            &disk,
            vec![skill("my-skill", "Code-defined.", "Prog version")],
        );
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert!(said(ready.load("my-skill").await).contains("File version"));
    }

    #[tokio::test]
    async fn test_combined_prompt_includes_both() {
        let disk = with_skill("file-skill");
        let source = join(
            &disk,
            vec![skill("prog-skill", "A code-defined skill.", "Body")],
        );
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert!(ready.prompt().contains("A test skill."));
        assert!(ready.prompt().contains("A code-defined skill."));
    }
}

mod test_skills_provider_factories {
    use super::*;

    #[tokio::test]
    async fn test_combined_skills() {
        let disk = with_skill("file-skill");
        let source = join(&disk, vec![skill("code-skill", "test", "body")]);
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.skills(), ["code-skill", "file-skill"]);
    }
}

mod test_load_skills_merging {
    use super::*;

    #[tokio::test]
    async fn test_file_skill_takes_precedence_over_code_skill() {
        let disk = with_skill("my-skill");
        let source = join(&disk, vec![skill("my-skill", "Code skill.", "Code body.")]);
        let skills = skills_of(&source).await;
        assert_eq!(names(&skills), ["my-skill"]);
        assert!(skills[0].as_file_skill().is_some());
    }
}

mod test_skills_source {
    use super::*;

    #[tokio::test]
    async fn test_file_skills_source_discovers_skills() {
        let disk = with_skill("my-skill");
        let skills = skills_of(&disk.source()).await;
        assert_eq!(names(&skills), ["my-skill"]);
        let path = skills[0].as_file_skill().unwrap().path();
        assert_eq!(path, disk.at("my-skill"));
    }

    #[tokio::test]
    async fn test_file_skills_source_with_extensions() {
        let disk = with_skill("my-skill");
        disk.write("my-skill/references/data.json", "{}");
        disk.write("my-skill/references/data.csv", "a,b");
        let source = disk.source().with_resource_extensions([".json"]);
        let skills = skills_of(&source).await;
        let json = skills[0].resource("references/data.json").await.unwrap();
        assert!(json.is_some());
        let table = skills[0].resource("references/data.csv").await.unwrap();
        assert!(table.is_none());
    }

    #[tokio::test]
    async fn test_provider_with_source_parameter() {
        let disk = with_skill("my-skill");
        let ready = ready(&SkillsProvider::from_source(disk.source())).await;
        assert_eq!(ready.skills(), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_composed_source_pipeline() {
        let disk = with_skill("file-skill");
        let code = ["code-skill", "internal"].map(|name| skill(name, "Code.", "Body."));
        let source = FilteringSkillsSource::new(join(&disk, code.into()), |skill, _| {
            skill.frontmatter().name() != "internal"
        });
        let skills = skills_of(&source).await;
        assert_eq!(names(&skills), ["file-skill", "code-skill"]);
    }
}

mod test_source_composition {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use agent_framework_skills::FileScriptCall;
    use serde_json::Value;

    use super::*;

    #[tokio::test]
    async fn test_file_skills_source_with_provider() {
        let disk = with_skill("my-skill");
        let source = DeduplicatingSkillsSource::new(disk.source());
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.skills(), ["my-skill"]);
    }

    #[tokio::test]
    async fn test_file_source_with_script_runner() {
        let disk = with_skill("my-skill");
        disk.write("my-skill/scripts/run.py", "print('hi')");
        let files = disk
            .source()
            .with_script_runner(async |_: FileScriptCall| ());
        let source = DeduplicatingSkillsSource::new(files);
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.skills(), ["my-skill"]);
        assert!(ready.tool_names().contains(&"run_skill_script"));
    }

    #[tokio::test]
    async fn test_per_source_runner() {
        let count = Arc::new(AtomicUsize::new(0));
        let runner = {
            let count = Arc::clone(&count);
            move |_: FileScriptCall| {
                count.fetch_add(1, Ordering::Relaxed);
                std::future::ready("source")
            }
        };
        let disk = with_skill("my-skill");
        disk.write("my-skill/scripts/run.py", "print('hi')");
        let files: FileSkillsSource = disk.source().with_script_runner(runner);
        let source = DeduplicatingSkillsSource::new(files);
        let ready = ready(&SkillsProvider::from_source(source)).await;
        let output = ready.run("my-skill", "scripts/run.py", Value::Null).await;
        assert_eq!(said(output), "source");
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }
}

/// Python looks into the provider to see its cache. Here a second skill shows if the folder is read again.
mod test_disable_caching {
    use std::time::Duration;

    use agent_framework_core::Clock;
    use agent_framework_skills::CachingSkillsSource;

    use super::super::cache::TestClock;
    use super::*;

    async fn count(provider: &SkillsProvider) -> usize {
        ready(provider).await.skills().len()
    }

    #[tokio::test]
    async fn test_caching_enabled_by_default() {
        let disk = with_skill("skill-a");
        let provider = SkillsProvider::from_files(disk.source());
        assert_eq!(count(&provider).await, 1);
        disk.skill("skill-b");
        assert_eq!(count(&provider).await, 1);
    }

    #[tokio::test]
    async fn test_disable_caching_via_constructor() {
        let disk = with_skill("skill-a");
        let provider = SkillsProvider::from_source(disk.source());
        assert_eq!(count(&provider).await, 1);
        disk.skill("skill-b");
        assert_eq!(count(&provider).await, 2);
    }

    /// The count of the skills after this number of seconds, when a skill came right after the start.
    async fn after(seconds: u64, interval: Option<Duration>) -> usize {
        let (disk, clock) = (with_skill("skill-a"), TestClock::new());
        let shared = Arc::clone(&clock) as Arc<dyn Clock>;
        let mut cached = CachingSkillsSource::new(disk.source()).with_clock(shared);
        if let Some(interval) = interval {
            cached = cached.with_refresh_interval(interval);
        }
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(cached));
        assert_eq!(count(&provider).await, 1);
        disk.skill("skill-b");
        clock.move_on(seconds);
        count(&provider).await
    }

    #[tokio::test]
    async fn test_cache_refresh_interval_defaults_to_none() {
        assert_eq!(after(1_000_000, None).await, 1);
    }

    #[tokio::test]
    async fn test_from_paths_threads_cache_refresh_interval() {
        let interval = Some(Duration::from_mins(10));
        assert_eq!(after(599, interval).await, 1);
        assert_eq!(after(600, interval).await, 2);
    }
}
