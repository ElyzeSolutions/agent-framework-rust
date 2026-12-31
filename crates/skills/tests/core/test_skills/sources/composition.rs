//! A provider over a source of the program.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_skills::{
    AggregatingSkillsSource, DeduplicatingSkillsSource, FilteringSkillsSource,
    InMemorySkillsSource, InlineSkill, Skill, SkillsProvider, SkillsSource, SkillsSourceContext,
};

use super::super::support::{asks, my_skill, ready, skill};
use super::Counting;

mod test_skills_source {
    use super::*;

    #[tokio::test]
    async fn test_provider_source_overrides_legacy_params() {
        let source = InMemorySkillsSource::new([skill("code-skill", "test", "body")]);
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.skills(), ["code-skill"]);
    }
}

mod test_source_composition {
    use super::*;

    #[tokio::test]
    async fn test_code_skills_with_provider() {
        let source = InMemorySkillsSource::new([skill("code-skill", "test", "body")]);
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(source));
        assert_eq!(ready(&provider).await.skills(), ["code-skill"]);
    }

    #[tokio::test]
    async fn test_multiple_code_skills() {
        let source = InMemorySkillsSource::new([
            skill("skill-a", "A", "body"),
            skill("skill-b", "B", "body"),
        ]);
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(source));
        assert_eq!(ready(&provider).await.skills(), ["skill-a", "skill-b"]);
    }

    #[tokio::test]
    async fn test_custom_source_with_provider() {
        let source = Counting::new(skill("custom", "test", "body"));
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(source));
        assert_eq!(ready(&provider).await.skills(), ["custom"]);
    }

    #[tokio::test]
    async fn test_filtering_source_excludes_skills() {
        let all = [
            skill("keep-me", "keep", "body"),
            skill("drop-me", "drop", "body"),
        ];
        let kept = FilteringSkillsSource::new(
            InMemorySkillsSource::new(all),
            |skill: &dyn Skill, _: &SkillsSourceContext| {
                skill.frontmatter().name().starts_with("keep")
            },
        );
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(kept));
        assert_eq!(ready(&provider).await.skills(), ["keep-me"]);
    }

    #[tokio::test]
    async fn test_dedup_across_sources() {
        let joined = AggregatingSkillsSource::new()
            .with(InMemorySkillsSource::new([skill("dup", "first", "body1")]))
            .with(InMemorySkillsSource::new([skill("dup", "second", "body2")]));
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(joined));
        let ready = ready(&provider).await;
        assert_eq!(ready.skills(), ["dup"]);
        assert!(ready.prompt().contains("first"));
        assert!(!ready.prompt().contains("second"));
    }

    #[tokio::test]
    async fn test_empty_source() {
        let source = InMemorySkillsSource::new(Vec::<InlineSkill>::new());
        let ready = ready(&SkillsProvider::from_source(source)).await;
        assert_eq!(ready.prompt, None);
        assert!(ready.tools.is_empty());
    }
}

mod test_skills_provider_factory_methods {
    use super::*;

    #[test]
    fn test_init_with_source_creates_provider() {
        let source = InMemorySkillsSource::new([my_skill()]);
        assert_eq!(SkillsProvider::from_source(source).id(), "agent_skills");
    }

    #[tokio::test]
    async fn test_init_with_source_uses_provided_source() {
        let source = Counting::new(my_skill());
        let provider = SkillsProvider::from_source(source.clone());
        assert_eq!(ready(&provider).await.skills(), ["my-skill"]);
        assert_eq!(source.asked(), 1);
    }
}

/// In Rust the program adds the cache itself, so nothing has to be switched off.
mod test_disable_caching {
    use std::time::Duration;

    use agent_framework_skills::CachingSkillsSource;

    use super::*;

    #[tokio::test]
    async fn test_custom_source_not_auto_cached() {
        let source = Counting::new(my_skill());
        let provider = SkillsProvider::from_source(source.clone());
        for asked in 1..=2 {
            ready(&provider).await;
            assert_eq!(source.asked(), asked);
        }
    }

    #[tokio::test]
    async fn test_context_aware_custom_source_not_leaked_across_contexts() {
        /// Each agent has a skill of its own.
        struct OfAgent;

        impl SkillsSource for OfAgent {
            fn skills<'a>(
                &'a self,
                context: &'a SkillsSourceContext,
            ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
                let agent = context.agent.name.as_deref().unwrap();
                let skill = skill(&format!("{agent}-skill"), "d", "body");
                Box::pin(std::future::ready(Ok(vec![skill.into()])))
            }
        }

        let provider = SkillsProvider::from_source(OfAgent);
        for (agent, other) in [("agent-a", "agent-b"), ("agent-b", "agent-a")] {
            let mut turn = Turn::default();
            turn.agent = asks(agent).agent;
            provider.before_run(&mut turn).await.unwrap();
            let prompt = format!("{:?}", turn.instructions);
            assert!(prompt.contains(&format!("{agent}-skill")));
            assert!(!prompt.contains(other));
        }
    }

    #[tokio::test]
    async fn test_disable_caching_rebuilds_on_every_call() {
        let source = Counting::new(my_skill());
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(source.clone()));
        ready(&provider).await;
        ready(&provider).await;
        assert_eq!(source.asked(), 2);
    }

    #[tokio::test]
    async fn test_disable_caching_before_run_rebuilds() {
        let provider = SkillsProvider::new([my_skill()]);
        for _ in 0..2 {
            assert_eq!(ready(&provider).await.skills(), ["my-skill"]);
        }
    }

    /// The question reaches the source one time when the program puts a cache in between.
    #[tokio::test]
    async fn test_default_wraps_builtin_source_in_caching() {
        let source = Counting::new(my_skill());
        let cached = CachingSkillsSource::new(source.clone());
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(cached));
        for _ in 0..2 {
            assert_eq!(ready(&provider).await.skills(), ["my-skill"]);
        }
        assert_eq!(source.asked(), 1);
    }

    #[tokio::test]
    async fn test_disable_caching_does_not_wrap_builtin_source() {
        let source = Counting::new(my_skill());
        let provider = SkillsProvider::from_source(DeduplicatingSkillsSource::new(source.clone()));
        ready(&provider).await;
        ready(&provider).await;
        assert_eq!(source.asked(), 2);
    }

    #[tokio::test]
    async fn test_cache_refresh_interval_threaded_into_builtin_caching() {
        let source = Counting::new(my_skill());
        let cached = CachingSkillsSource::new(source.clone()).with_refresh_interval(Duration::ZERO);
        let provider = SkillsProvider::from_source(cached);
        ready(&provider).await;
        ready(&provider).await;
        assert_eq!(source.asked(), 2);
    }
}
