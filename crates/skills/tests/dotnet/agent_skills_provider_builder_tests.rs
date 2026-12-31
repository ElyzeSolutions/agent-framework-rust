//! `AgentSkillsProviderBuilderTests`: the settings of a provider.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::{ContextProvider, Instructions};
use agent_framework_skills::{
    CachingSkillsSource, InMemorySkillsSource, InlineSkill, SkillsProvider,
};

use crate::support::{CountingSource, skill, tool_names, turn};

#[tokio::test]
async fn build_fluent_chaining_returns_same_builder() {
    let source = InMemorySkillsSource::new([skill("test")]);
    let provider = SkillsProvider::from_source(source)
        .with_template("Skills:\n{skills}")
        .unwrap()
        .with_id("own")
        .without_scripts()
        .load_without_approval();
    // Each setting keeps the ones before it.
    assert_eq!(provider.id(), "own");
    let turn = turn(&provider).await;
    let [Instructions::Text(prompt)] = &turn.instructions[..] else {
        panic!("one text");
    };
    assert!(prompt.starts_with("Skills:\n  <skill>\n    <name>test</name>"));
    assert_eq!(tool_names(&turn), ["load_skill", "read_skill_resource"]);
}

#[tokio::test]
async fn build_no_source_configured_succeeds() {
    let provider = SkillsProvider::new(Vec::<InlineSkill>::new());
    let turn = turn(&provider).await;
    assert!(turn.instructions.is_empty() && turn.tools.is_empty());
}

#[tokio::test]
async fn build_with_cache_enabled_caches_skills_async() {
    let calls = Arc::new(AtomicUsize::new(0));
    let source = CountingSource {
        calls: Arc::clone(&calls),
        skills: vec![skill("skill-a").into()],
    };
    let provider = SkillsProvider::from_source(CachingSkillsSource::new(source));
    for _ in 0..2 {
        assert_eq!(turn(&provider).await.instructions.len(), 1);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
