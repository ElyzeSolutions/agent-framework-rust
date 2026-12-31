//! Where skills come from.

mod cache;
mod list;

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{AgentInfo, BoxFuture, Session, Values};

pub use cache::{CachingSkillsSource, SkillsCacheLimits};
pub use list::{
    AggregatingSkillsSource, DeduplicatingSkillsSource, FilteringSkillsSource, InMemorySkillsSource,
};

use crate::Skill;

/// Who asks for the skills.
#[derive(Debug, Clone, Default)]
pub struct SkillsSourceContext {
    /// The agent of the run.
    pub agent: AgentInfo,
    /// The session of the run.
    pub session: Option<Session>,
    /// Values of the program, for example the person who asks.
    pub values: Values,
}

/// Gives the skills of a run. It is asked before each run, so the answer can depend on the agent, the session and the person.
pub trait SkillsSource: Send + Sync {
    /// The skills, in the order of the source.
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>>;

    /// True when the skills belong to the person who asks, for example because they keep the sign-in of the run. Then a
    /// [`CachingSkillsSource`] without a key does not keep them.
    ///
    /// A source around another one must pass the call on. The default is no.
    fn is_personal(&self) -> bool {
        false
    }
}

#[deny(clippy::missing_trait_methods)]
impl<T: SkillsSource + ?Sized> SkillsSource for Arc<T> {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        (**self).skills(context)
    }

    fn is_personal(&self) -> bool {
        (**self).is_personal()
    }
}
