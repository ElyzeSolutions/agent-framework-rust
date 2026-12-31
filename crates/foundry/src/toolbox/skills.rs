//! The skills of a toolbox.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_mcp::{McpServer, McpSkillsSource};
use agent_framework_skills::{
    CachingSkillsSource, DeduplicatingSkillsSource, Skill, SkillsProvider, SkillsSource,
    SkillsSourceContext,
};

use super::caller::{CallerKey, Callers};

type Cache = Arc<CachingSkillsSource<McpSkillsSource>>;

/// The skills that a toolbox lists in `skill://index.json`.
///
/// It keeps the list for the last caller only. So nobody gets a skill that was read for another person, and many calls do not fill the
/// memory. A skill keeps the sign-in of the run that found it: do not give it to another run.
pub struct ToolboxSkills {
    source: McpSkillsSource,
    callers: Arc<Callers>,
    refresh_interval: Option<Duration>,
    is_cached: bool,
    last: Mutex<Option<(CallerKey, Cache)>>,
}

impl ToolboxSkills {
    pub(super) fn new(server: McpServer, callers: Arc<Callers>) -> Self {
        Self {
            source: McpSkillsSource::new(server),
            callers,
            refresh_interval: None,
            is_cached: true,
            last: Mutex::default(),
        }
    }

    /// Reads the list again when it is as old as this. Without it, the list stays as long as the caller is the same.
    #[must_use]
    pub const fn refresh_interval(mut self, interval: Duration) -> Self {
        self.refresh_interval = Some(interval);
        self
    }

    /// Reads the list again for each run.
    #[must_use]
    pub const fn without_cache(mut self) -> Self {
        self.is_cached = false;
        self
    }

    /// Changes the limits for skills in archives.
    ///
    /// # Errors
    ///
    /// The ones of the function.
    pub fn archives(
        mut self,
        change: impl FnOnce(McpSkillsSource) -> Result<McpSkillsSource>,
    ) -> Result<Self> {
        self.source = change(self.source)?;
        Ok(self)
    }

    /// The context provider for an agent. Each tool of it needs an approval. For an agent that nobody watches, switch it off with
    /// [`load_without_approval`](SkillsProvider::load_without_approval) and
    /// [`read_without_approval`](SkillsProvider::read_without_approval).
    #[must_use]
    pub fn into_provider(self) -> SkillsProvider {
        SkillsProvider::from_source(DeduplicatingSkillsSource::new(self))
    }

    fn cache(&self, key: CallerKey) -> Cache {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, cache)) = last.as_ref().filter(|(known, _)| *known == key) {
            return Arc::clone(cache);
        }
        // The whole cache belongs to this caller, so it needs only one key.
        let cache = CachingSkillsSource::new(self.source.clone());
        let mut cache = cache.with_key(|_| Some(String::new()));
        if let Some(interval) = self.refresh_interval {
            cache = cache.with_refresh_interval(interval);
        }
        let cache = Arc::new(cache);
        *last = Some((key, Arc::clone(&cache)));
        cache
    }
}

impl SkillsSource for ToolboxSkills {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async move {
            if !self.is_cached {
                return self.source.skills(context).await;
            }
            let caller = self.callers.caller(&context.values)?;
            self.cache(caller.key).skills(context).await
        })
    }

    fn is_personal(&self) -> bool {
        true
    }
}
