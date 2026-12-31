//! Sources that hold, join or change a list.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session};
use agent_framework_skills::{
    AggregatingSkillsSource, CachingSkillsSource, DeduplicatingSkillsSource, FilteringSkillsSource,
    InMemorySkillsSource, Skill, SkillsSource, SkillsSourceContext,
};

use super::super::support::{asks, skill};
use super::names;

mod test_skills_source {
    use super::*;

    #[tokio::test]
    async fn test_in_memory_skills_source_returns_all_skills() {
        let source = InMemorySkillsSource::new([
            skill("skill-a", "A", "body"),
            skill("skill-b", "B", "body"),
        ]);
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&skills), ["skill-a", "skill-b"]);
    }

    #[tokio::test]
    async fn test_aggregating_source_combines_sources() {
        let source = AggregatingSkillsSource::new()
            .with(InMemorySkillsSource::new([skill("skill-a", "A", "body")]))
            .with(InMemorySkillsSource::new([skill("skill-b", "B", "body")]));
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&skills), ["skill-a", "skill-b"]);
    }

    #[tokio::test]
    async fn test_filtering_source_filters_by_predicate() {
        let all = [
            skill("keep-me", "keep", "body"),
            skill("drop-me", "drop", "body"),
        ];
        let source = FilteringSkillsSource::new(
            InMemorySkillsSource::new(all),
            |skill: &dyn Skill, _: &SkillsSourceContext| {
                skill.frontmatter().name().starts_with("keep")
            },
        );
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&skills), ["keep-me"]);
    }

    #[tokio::test]
    async fn test_deduplicating_source_removes_duplicates() {
        let source = DeduplicatingSkillsSource::new(InMemorySkillsSource::new([
            skill("my-skill", "first", "body1"),
            skill("my-skill", "second", "body2"),
            skill("other", "other", "body3"),
        ]));
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&skills), ["my-skill", "other"]);
        assert_eq!(skills[0].frontmatter().description(), "first");
    }

    /// Rust needs no base class: a source that wraps another one passes the question on.
    #[tokio::test]
    async fn test_delegating_source_delegates() {
        struct Passes<S>(S);

        impl<S: SkillsSource> SkillsSource for Passes<S> {
            fn skills<'a>(
                &'a self,
                context: &'a SkillsSourceContext,
            ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
                self.0.skills(context)
            }
        }

        let source = Passes(InMemorySkillsSource::new([skill(
            "test-skill",
            "test",
            "body",
        )]));
        let skills = source.skills(&asks("test-agent")).await.unwrap();
        assert_eq!(names(&skills), ["test-skill"]);
    }
}

mod test_skills_source_context {
    use super::*;

    #[test]
    fn test_context_exposes_agent_and_session() {
        let mut context = asks("test-agent");
        assert_eq!(context.agent.name.as_deref(), Some("test-agent"));
        assert!(context.session.is_none());
        let session = Session::new();
        let id = session.id().to_owned();
        context.session = Some(session);
        assert_eq!(context.session.unwrap().id(), id);
    }

    #[tokio::test]
    async fn test_context_flows_through_decorator_pipeline() {
        /// Writes down who asks.
        struct Recording(Arc<Mutex<Vec<String>>>);

        impl SkillsSource for Recording {
            fn skills<'a>(
                &'a self,
                context: &'a SkillsSourceContext,
            ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
                let name = context.agent.name.as_deref().unwrap().to_owned();
                self.0.lock().unwrap().push(name);
                let skills = vec![skill("skill-a", "A", "body").into()];
                Box::pin(std::future::ready(Ok(skills)))
            }
        }

        let received = Arc::default();
        let inner = CachingSkillsSource::new(Recording(Arc::clone(&received)));
        let source = DeduplicatingSkillsSource::new(inner);
        let skills = source.skills(&asks("agent-x")).await.unwrap();
        assert_eq!(names(&skills), ["skill-a"]);
        assert_eq!(*received.lock().unwrap(), ["agent-x"]);
    }

    #[tokio::test]
    async fn test_filtering_predicate_receives_context() {
        let all = [skill("agent-x", "A", "body"), skill("agent-y", "B", "body")];
        let source = FilteringSkillsSource::new(
            InMemorySkillsSource::new(all),
            |skill: &dyn Skill, context: &SkillsSourceContext| {
                context.agent.name.as_deref() == Some(skill.frontmatter().name())
            },
        );
        for agent in ["agent-x", "agent-y"] {
            let skills = source.skills(&asks(agent)).await.unwrap();
            assert_eq!(names(&skills), [agent]);
        }
    }
}
