//! A fixed list, and sources that change the list of another source.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use tracing::warn;

use super::{SkillsSource, SkillsSourceContext};
use crate::Skill;

/// A fixed list of skills. Each run gets the same ones.
#[derive(Clone, Default)]
pub struct InMemorySkillsSource {
    skills: Vec<Arc<dyn Skill>>,
}

impl InMemorySkillsSource {
    /// A source of these skills.
    pub fn new<S: Into<Arc<dyn Skill>>>(skills: impl IntoIterator<Item = S>) -> Self {
        Self {
            skills: skills.into_iter().map(Into::into).collect(),
        }
    }
}

impl SkillsSource for InMemorySkillsSource {
    fn skills<'a>(
        &'a self,
        _context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        mark_feature_used(features::IN_MEMORY_SKILLS_SOURCE);
        Box::pin(std::future::ready(Ok(self.skills.clone())))
    }
}

/// Keeps the first skill of each name, without regard to case. The model finds a skill by its name, so a second one could never be
/// found.
#[derive(Debug, Clone)]
pub struct DeduplicatingSkillsSource<S> {
    inner: S,
}

impl<S: SkillsSource> DeduplicatingSkillsSource<S> {
    /// Removes the duplicates of this source.
    pub fn new(inner: S) -> Self {
        Self { inner }
    }
}

impl<S: SkillsSource> SkillsSource for DeduplicatingSkillsSource<S> {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            let mut skills = self.inner.skills(context).await?;
            let mut seen = HashSet::new();
            skills.retain(|skill| {
                let name = skill.frontmatter().name();
                let is_new = seen.insert(name.to_lowercase());
                if !is_new {
                    warn!("Duplicate skill name '{name}': the later skill is skipped");
                }
                is_new
            });
            Ok(skills)
        })
    }

    fn is_personal(&self) -> bool {
        self.inner.is_personal()
    }
}

/// Keeps the skills that a rule of the program allows.
#[derive(Debug, Clone)]
pub struct FilteringSkillsSource<S, F> {
    inner: S,
    keep: F,
}

impl<S, F> FilteringSkillsSource<S, F>
where
    S: SkillsSource,
    F: Fn(&dyn Skill, &SkillsSourceContext) -> bool + Send + Sync,
{
    /// Keeps the skills of this source for which `keep` says true.
    pub fn new(inner: S, keep: F) -> Self {
        Self { inner, keep }
    }
}

impl<S, F> SkillsSource for FilteringSkillsSource<S, F>
where
    S: SkillsSource,
    F: Fn(&dyn Skill, &SkillsSourceContext) -> bool + Send + Sync,
{
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            let mut skills = self.inner.skills(context).await?;
            skills.retain(|skill| (self.keep)(&**skill, context));
            Ok(skills)
        })
    }

    fn is_personal(&self) -> bool {
        self.inner.is_personal()
    }
}

/// Joins the skills of several sources in their order. It does not remove duplicates, see [`DeduplicatingSkillsSource`]. When one
/// source fails, the join fails: a run must not go on with a part of the skills and nobody knows.
#[derive(Clone, Default)]
pub struct AggregatingSkillsSource {
    sources: Vec<Arc<dyn SkillsSource>>,
}

impl AggregatingSkillsSource {
    /// A join without a source.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a source at the end.
    #[must_use]
    pub fn with(mut self, source: impl SkillsSource + 'static) -> Self {
        self.sources.push(Arc::new(source));
        self
    }
}

impl SkillsSource for AggregatingSkillsSource {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            let mut skills = Vec::new();
            for source in &self.sources {
                skills.append(&mut source.skills(context).await?);
            }
            Ok(skills)
        })
    }

    fn is_personal(&self) -> bool {
        self.sources.iter().any(SkillsSource::is_personal)
    }
}
