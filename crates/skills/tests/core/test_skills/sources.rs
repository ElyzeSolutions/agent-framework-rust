//! Where skills come from.

mod cache;
mod composition;
mod files;
mod lists;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_skills::{InlineSkill, Skill, SkillsSource, SkillsSourceContext};

/// Counts how many times somebody asks.
#[derive(Clone)]
struct Counting {
    asked: Arc<AtomicUsize>,
    skill: InlineSkill,
}

impl Counting {
    fn new(skill: InlineSkill) -> Self {
        Self {
            asked: Arc::default(),
            skill,
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

impl SkillsSource for Counting {
    /// Each answer has a new object, so a test can see where a list comes from.
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::ready(Ok(vec![self.skill.clone().into()])))
    }
}

fn names(skills: &[Arc<dyn Skill>]) -> Vec<&str> {
    let names = skills.iter().map(|skill| skill.frontmatter().name());
    names.collect()
}

/// True when both lists hold the same objects.
fn is_same(a: &[Arc<dyn Skill>], b: &[Arc<dyn Skill>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}
