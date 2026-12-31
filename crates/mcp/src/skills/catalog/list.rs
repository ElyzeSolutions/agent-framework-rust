//! The list of the skills of a server, for one part of the cache.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::sync::Mutex;

use super::answer::{Listed, Page, one_skill};
use super::cache::{Until, earlier, is_fresh, until};
use super::skill::Shared;
use super::store::Kept;
use super::{Setup, wrong};
use crate::McpError;
use crate::link::McpRequest;
use crate::result::size_within;
use crate::server::Pauses;
use crate::skills::{INVALID_PARAMS, RESOURCE_NOT_FOUND};

struct Loaded {
    skills: Vec<Arc<Shared>>,
    until: Until,
}

/// The list and its age. One caller asks the server, the others wait and use what it found.
pub(super) struct List {
    setup: Arc<Setup>,
    has_key: bool,
    loaded: Mutex<Option<Kept<Loaded>>>,
}

impl List {
    pub(super) fn new(setup: &Arc<Setup>, has_key: bool) -> Self {
        Self {
            setup: Arc::clone(setup),
            has_key,
            loaded: Mutex::default(),
        }
    }

    /// The skills. When the server fails or is too slow, the old list stays, and the next caller asks again.
    pub(super) async fn skills(&self, values: &Values) -> Result<Vec<Arc<Shared>>> {
        let server = self.setup.server.core();
        // The list can be there already, and then nobody needs a connection. So the time of a new sign-in counts here.
        let never = Pauses::default();
        let load = self.fresh_skills(values);
        server.in_discovery_time(&never, load).await
    }

    async fn fresh_skills(&self, values: &Values) -> Result<Vec<Arc<Shared>>> {
        let mut place = self.loaded.lock().await;
        let now = self.setup.clock.now();
        let loaded = place.as_ref().and_then(Kept::get);
        let new = match loaded.filter(|list| is_fresh(list.until, now)) {
            None => self.load(values).await?,
            Some(list) if !list.skills.iter().any(|skill| skill.is_old()) => {
                return Ok(list.skills.clone());
            }
            Some(list) => Loaded {
                skills: self.renew(&list.skills, values).await?,
                until: list.until,
            },
        };
        let bytes = new.skills.iter().map(|skill| skill.bytes());
        let bytes = bytes.fold(0, usize::saturating_add);
        let new = Arc::new(new);
        // The old list makes room for the new one.
        *place = None;
        *place = Some(self.setup.store.keep(&new, bytes));
        Ok(new.skills.clone())
    }

    /// Loads all pages. It is as old as its oldest page.
    async fn load(&self, values: &Values) -> Result<Loaded> {
        let limits = &self.setup.limits;
        let (mut skills, mut places) = (Vec::new(), HashSet::new());
        let (mut end, mut scope, mut cursor) = (None, None, None);
        // Each answer has this limit, and all pages together have the same one, as in the lists of tools.
        let limit = self.setup.server.core().settings.max_response_bytes.get();
        let mut bytes_left = limit;
        for _ in 0..limits.pages {
            let request = McpRequest::ListSkills { cursor };
            let server = self.setup.server.core();
            let answer = server.send(&request, "skill", "list", values).await?;
            let received = self.setup.clock.now();
            // Counts them before anything is read, so a huge list costs nothing more.
            let listed = answer.get("skills").and_then(serde_json::Value::as_array);
            if listed.map_or(0, Vec::len) > limits.skills.saturating_sub(skills.len()) {
                let limit = limits.skills;
                return Err(wrong(format!(
                    "Skill discovery exceeds the maximum allowed skill count ({limit})."
                )));
            }
            let Some(bytes) = size_within(&answer, bytes_left) else {
                let cause = McpError::TooLarge { limit };
                let text = format!("Failed to load skills: {cause}");
                return Err(cause.into_error(ErrorKind::InvalidValue, text));
            };
            bytes_left -= bytes;
            let page = Page::read(answer)?;
            let of_page = page.terms.cache_scope;
            let of_page = self.setup.scope_of(of_page, self.has_key, "skills/list")?;
            if *scope.get_or_insert(of_page) != of_page {
                return Err(wrong(
                    "All skills/list pages must declare the same cacheScope.",
                ));
            }
            end = earlier(end, until(received, self.setup.ttl_of(page.terms.ttl_ms)));
            if let Some(next) = &page.next
                && !places.insert(next.clone())
            {
                return Err(wrong(
                    "The skills/list result contains a repeated pagination cursor.",
                ));
            }
            for skill in page.skills {
                skills.push(Listed::read("skills/list", skill)?);
            }
            cursor = page.next;
            if cursor.is_none() {
                let skills = skills.into_iter().map(|skill| self.skill(skill, None));
                return Ok(Loaded {
                    skills: skills.collect::<Result<_>>()?,
                    until: end,
                });
            }
        }
        let limit = limits.pages;
        Err(wrong(format!(
            "Skill discovery exceeds the maximum allowed page count ({limit})."
        )))
    }

    /// Asks for each old skill. The others stay the same objects.
    async fn renew(&self, skills: &[Arc<Shared>], values: &Values) -> Result<Vec<Arc<Shared>>> {
        let mut new = Vec::with_capacity(skills.len());
        for skill in skills {
            if !skill.is_old() {
                new.push(Arc::clone(skill));
            } else if let Some(skill) = self.ask(skill.uri(), values).await? {
                new.push(skill);
            }
        }
        Ok(new)
    }

    /// One skill. `None`: the server does not have it any more.
    async fn ask(&self, uri: &str, values: &Values) -> Result<Option<Arc<Shared>>> {
        let request = McpRequest::GetSkill {
            uri: uri.to_owned(),
        };
        let server = self.setup.server.core();
        let answer = match server.send(&request, "skill", uri, values).await {
            Ok(answer) => answer,
            Err(error) if is_gone(&error) => return Ok(None),
            Err(error) => return Err(error),
        };
        let received = self.setup.clock.now();
        let (skill, terms) = one_skill(answer)?;
        if skill.uri != uri {
            return Err(wrong(format!(
                "The skills/get result must describe the requested skill '{uri}'."
            )));
        }
        self.setup
            .scope_of(terms.cache_scope, self.has_key, "skills/get")?;
        let end = until(received, self.setup.ttl_of(terms.ttl_ms));
        self.skill(skill, end).map(Some)
    }

    fn skill(&self, skill: Listed, until: Until) -> Result<Arc<Shared>> {
        Shared::new(&self.setup, self.has_key, skill, until).map(Arc::new)
    }
}

fn is_gone(error: &Error) -> bool {
    let error = error.downcast_ref();
    matches!(
        error,
        Some(McpError::Rpc {
            code: INVALID_PARAMS | RESOURCE_NOT_FOUND,
            ..
        })
    )
}
