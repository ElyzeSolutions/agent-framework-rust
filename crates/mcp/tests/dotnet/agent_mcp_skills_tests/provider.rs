//! The skills of a server in an agent.

use agent_framework_core::{ContextProvider, Turn};
use agent_framework_skills::{
    AggregatingSkillsSource, CachingSkillsSource, InMemorySkillsSource, InlineSkill, LOAD_SKILL,
    READ_SKILL_RESOURCE, Skill, SkillFrontmatter, SkillsProvider, SkillsSource,
    SkillsSourceContext,
};
use serde_json::{Value, json};

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;

use crate::kit::{Shop, TEXT, entry, list, list_for};
use crate::support::{find, run, text};

/// What the model learns in one run.
async fn instructions(provider: &SkillsProvider) -> String {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    format!("{:?}", turn.instructions)
}

#[tokio::test]
async fn use_mcp_skills_server_with_skills_extension_exposes_working_skill_tools_async() {
    let shop = Shop::new(list([entry()]));
    let provider = SkillsProvider::from_source(shop.catalog())
        .load_without_approval()
        .read_without_approval();
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    let load = find(&turn.tools, LOAD_SKILL);
    let read = find(&turn.tools, READ_SKILL_RESOURCE);
    let loaded = run(load, json!({"skill_name": "unit-converter"})).await;
    let arguments =
        json!({"skill_name": "unit-converter", "resource_name": "references/checklist.md"});
    let read = run(read, arguments).await;
    assert!(format!("{:?}", turn.instructions).contains("unit-converter"));
    assert_eq!(text(&loaded.unwrap()), TEXT);
    assert_eq!(text(&read.unwrap()), "Checklist.");
}

#[tokio::test]
async fn use_mcp_skills_disable_caching_lets_source_apply_ttl_async() {
    for (has_cache, ttl, calls) in [(false, 60_000, 1), (false, 0, 2), (true, 0, 1)] {
        let shop = Shop::new(list_for(ttl, [entry()]));
        let provider = if has_cache {
            SkillsProvider::from_source(CachingSkillsSource::new(shop.catalog()))
        } else {
            SkillsProvider::from_source(shop.catalog())
        };
        for _ in 0..2 {
            assert!(instructions(&provider).await.contains("unit-converter"));
        }
        assert_eq!(shop.lists(), calls);
        assert!(shop.read().is_empty());
    }
}

/// Counts how many times it is asked.
struct Counted(InMemorySkillsSource, Arc<AtomicUsize>);

impl SkillsSource for Counted {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.skills(context)
    }
}

#[tokio::test]
async fn agent_skills_provider_mixed_sources_caches_decorated_source_and_honors_mcp_ttl_async() {
    for (ttl, calls) in [(json!(60_000), 1), (json!(0), 2), (Value::Null, 2)] {
        let shop = Shop::new(list_for(ttl, [entry()]));
        let frontmatter = SkillFrontmatter::new("local-skill", "A local skill.").unwrap();
        let local: Arc<dyn Skill> = Arc::new(InlineSkill::new(frontmatter, "Local."));
        let count = Arc::new(AtomicUsize::new(0));
        let local = Counted(InMemorySkillsSource::new([local]), Arc::clone(&count));
        let source = AggregatingSkillsSource::new()
            .with(CachingSkillsSource::new(local))
            .with(shop.catalog());
        let provider = SkillsProvider::from_source(source);
        for _ in 0..2 {
            let text = instructions(&provider).await;
            assert!(text.contains("local-skill") && text.contains("unit-converter"));
        }
        assert_eq!(shop.lists(), calls);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
