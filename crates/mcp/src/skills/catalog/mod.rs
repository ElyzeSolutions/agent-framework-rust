//! Skills that a server lists with `skills/list`, with a cache that follows what the server says about the age of its answers.

mod answer;
mod cache;
mod compare;
mod document;
mod frontmatter;
mod list;
mod parts;
mod rules;
mod skill;
mod store;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Clock, SystemClock};
use agent_framework_skills::{Skill, SkillFrontmatter, SkillsSource, SkillsSourceContext};
use tracing::{debug, info};

use self::answer::Scope;
use self::list::List;
pub use self::parts::CatalogParts;
use self::parts::Parts;
use self::skill::CatalogSkill;
pub use self::store::CatalogCache;
use self::store::Store;
use crate::McpServer;
use crate::error::wrong_setting;

type SelectKey =
    dyn for<'a> Fn(&'a SkillsSourceContext) -> BoxFuture<'a, Result<String>> + Send + Sync;
type ChooseTtl = dyn Fn(Option<Duration>) -> Duration + Send + Sync;
type Filter = dyn Fn(&str, &SkillFrontmatter) -> bool + Send + Sync;

/// How much a [`McpSkillCatalog`] takes from a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLimits {
    /// The most pages of the list. An empty page counts too. The default is 10.
    pub pages: usize,
    /// The most skills on all pages. The default is 100.
    pub skills: usize,
    /// The most files of one skill, with its `SKILL.md`. The default is 512.
    pub resources: usize,
    /// The most bytes of all files of one skill in the cache. The default is 16 MiB.
    pub bytes: usize,
}

impl Default for CatalogLimits {
    fn default() -> Self {
        Self {
            pages: 10,
            skills: 100,
            resources: 512,
            bytes: 16 * 1024 * 1024,
        }
    }
}

type Limits = CatalogLimits;

/// What all parts of the catalog use.
struct Setup {
    server: McpServer,
    limits: Limits,
    /// All that the parts keep.
    store: Arc<Store>,
    ttl: Option<Arc<ChooseTtl>>,
    clock: Arc<dyn Clock>,
}

impl Setup {
    fn ttl_of(&self, server: Option<Duration>) -> Duration {
        match &self.ttl {
            Some(choose) => choose(server),
            None => server.unwrap_or_default(),
        }
    }

    /// Who may see an answer. An answer for one person must not go into a cache for all.
    fn scope_of(&self, scope: Option<Scope>, has_key: bool, method: &str) -> Result<Scope> {
        let scope = scope.unwrap_or_else(|| {
            // Safe in a log: `method` is the name of a request.
            debug!("The {method} answer of an MCP server does not say who may see it");
            // When each person has a sign-in, the answer can depend on it.
            let has_persons = !has_key && self.server.core().settings.credentials.is_some();
            if has_persons {
                Scope::Private
            } else {
                Scope::Public
            }
        });
        if scope == Scope::Private && !has_key {
            return Err(wrong(format!(
                "The {method} response is private, but the catalog has no cache key. Set `McpSkillCatalog::cache_key` to a key of \
                 the person who asks."
            )));
        }
        Ok(scope)
    }
}

/// Finds the skills that a server lists with `skills/list`, the extension `io.modelcontextprotocol/skills`.
///
/// A server that does not have the extension has no skills here, and gets no request. For a list in the resource `skill://index.json`
/// there is [`McpSkillsSource`](super::McpSkillsSource).
///
/// The list has only names and descriptions. A `SKILL.md` and the documents are loaded when the model asks for them. When the server
/// lists the files of a skill with their size and digest, each file is compared with it, and other files do not exist for the model. All
/// metadata in the `SKILL.md` must be equal to the list.
///
/// The catalog keeps each answer for the time that the server says, and asks again on the next use after it. An answer without a time is
/// asked for each time. So do not put another cache around it. When a file is not the one of the list, the catalog asks for this skill
/// again before the next run; a run that has the skill already keeps the text that it knows.
///
/// The cache has a limit for all skills and all keys together, see [`CatalogCache`].
///
/// All callers share the cache, but each skill uses the sign-in of the run that found it. When the answers depend on the person, set
/// [`cache_key`](Self::cache_key).
///
/// The server decides what goes to the model, so connect only a server that you trust. A digest does not prove that a text is good: it
/// comes from the same server.
pub struct McpSkillCatalog {
    setup: Arc<Setup>,
    key: Option<Arc<SelectKey>>,
    filter: Option<Arc<Filter>>,
    /// The list for all callers, when there is no key.
    list: List,
    parts: Parts,
}

impl McpSkillCatalog {
    /// The skills of this server. The tools of the same server can be in use too.
    #[must_use]
    pub fn new(server: McpServer) -> Self {
        let setup = Setup {
            server,
            limits: Limits::default(),
            store: Arc::default(),
            ttl: None,
            clock: Arc::new(SystemClock),
        };
        Self::of(setup, None, None, Parts::default())
    }

    fn of(
        setup: Setup,
        key: Option<Arc<SelectKey>>,
        filter: Option<Arc<Filter>>,
        parts: Parts,
    ) -> Self {
        let setup = Arc::new(setup);
        let list = List::new(&setup, false);
        Self {
            setup,
            key,
            filter,
            list,
            parts,
        }
    }

    /// Changes what all parts use. Nothing is loaded before the first use, so nothing is lost.
    fn change(self, change: impl FnOnce(&mut Setup)) -> Self {
        let old = &self.setup;
        let mut setup = Setup {
            server: old.server.clone(),
            limits: old.limits.clone(),
            store: Arc::clone(&old.store),
            ttl: old.ttl.clone(),
            clock: Arc::clone(&old.clock),
        };
        change(&mut setup);
        Self::of(setup, self.key, self.filter, self.parts)
    }

    /// Sets how much the server may send. More is an error, and never a part of the list.
    ///
    /// # Errors
    ///
    /// A limit is zero.
    pub fn limits(self, limits: CatalogLimits) -> Result<Self> {
        let numbers = [
            ("pages", limits.pages),
            ("skills", limits.skills),
            ("resources", limits.resources),
            ("bytes", limits.bytes),
        ];
        if let Some((name, _)) = numbers.into_iter().find(|(_, number)| *number == 0) {
            return Err(wrong_setting(format!("{name} must be positive.")));
        }
        Ok(self.change(|setup| setup.limits = limits))
    }

    /// Keeps a cache for each key, for example for the id of the person. It is needed when the answers of the server depend on who asks.
    ///
    /// The key must belong to the sign-in that the server gets. Use an id, and never a token. An error or a blank key stops the search.
    #[must_use]
    pub fn cache_key<F>(mut self, key: F) -> Self
    where
        F: for<'a> Fn(&'a SkillsSourceContext) -> BoxFuture<'a, Result<String>>
            + Send
            + Sync
            + 'static,
    {
        self.key = Some(Arc::new(key));
        self
    }

    /// Sets how many keys the cache holds, and for how long.
    ///
    /// # Errors
    ///
    /// A time is zero.
    pub fn parts(mut self, parts: CatalogParts) -> Result<Self> {
        parts.check()?;
        self.parts.limits = parts;
        Ok(self)
    }

    /// Sets how much the cache holds in total, for all skills and all keys.
    ///
    /// A run that has a skill can go on when its list or its files leave the cache: a file is then read again. Only when the server
    /// changed the file since then, the run gets an error in place of the text that it knew.
    #[must_use]
    pub fn cache(self, limits: CatalogCache) -> Self {
        self.change(|setup| setup.store = Arc::new(Store::new(limits)))
    }

    /// Chooses how long an answer is fresh. The function gets the time of the server, or `None` when the server says none. With zero the
    /// catalog asks each time.
    #[must_use]
    pub fn ttl(
        self,
        choose: impl Fn(Option<Duration>) -> Duration + Send + Sync + 'static,
    ) -> Self {
        self.change(|setup| setup.ttl = Some(Arc::new(choose)))
    }

    /// Takes only skills for which the function gives true. It gets the address of the `SKILL.md` as the server wrote it.
    #[must_use]
    pub fn filter(
        mut self,
        keep: impl Fn(&str, &SkillFrontmatter) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.filter = Some(Arc::new(keep));
        self
    }

    /// Sets the clock. A test can move it.
    #[must_use]
    pub fn clock(self, clock: Arc<dyn Clock>) -> Self {
        self.change(|setup| setup.clock = clock)
    }

    async fn find(&self, context: &SkillsSourceContext) -> Result<Vec<Arc<dyn Skill>>> {
        mark_feature_used(features::MCP_SKILLS_SOURCE);
        let (server, values) = (&self.setup.server, &context.values);
        if !server.facts(values).await?.skills {
            debug!(
                server = server.name(),
                "the MCP server has no extension for skills"
            );
            return Ok(Vec::new());
        }
        let skills = match &self.key {
            None => self.list.skills(values).await?,
            Some(select) => {
                let key = select(context).await?;
                if key.trim().is_empty() {
                    let text = "The cache key of a skill catalog must not be blank.";
                    return Err(Error::new(ErrorKind::InvalidValue, text));
                }
                let list = self.parts.list(&key, &self.setup);
                list.skills(values).await?
            }
        };
        info!(
            server = server.name(),
            "Loaded {} skills from an MCP server",
            skills.len()
        );
        let keeps = |skill: &Arc<skill::Shared>| {
            let filter = self.filter.as_ref();
            filter.is_none_or(|keep| keep(skill.uri(), skill.frontmatter()))
        };
        let skills = skills.into_iter().filter(keeps).map(|shared| {
            let values = values.clone();
            Arc::new(CatalogSkill { shared, values }) as Arc<dyn Skill>
        });
        Ok(skills.collect())
    }
}

impl SkillsSource for McpSkillCatalog {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(self.find(context))
    }

    fn is_personal(&self) -> bool {
        self.key.is_some() || self.setup.server.core().settings.credentials.is_some()
    }
}

/// The server sent something that breaks the rules, or more than the limits allow.
fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
