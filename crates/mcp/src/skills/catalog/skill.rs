//! One skill of the list, and its files.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::log_private;
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{BoxFuture, ToolContext, Values};
use agent_framework_skills::{Skill, SkillFrontmatter, SkillResource};
use tracing::{error, warn};

use super::answer::{self, Listed};
use super::cache::{Cache, Entry, Until, is_fresh, until};
use super::document::{Document, Named};
use super::rules::{self, Expected};
use super::{Setup, compare, frontmatter, wrong};
use crate::link::McpRequest;
use crate::skills::{guarded_text, is_not_there, name};

/// What all persons of one part of the cache share. It never holds a value of a person.
pub(super) struct Shared {
    setup: Arc<Setup>,
    has_key: bool,
    frontmatter: SkillFrontmatter,
    /// All metadata of the list.
    metadata: JsonMap,
    uri: String,
    /// The bytes of the skill in the list.
    bytes: usize,
    root: String,
    /// Nothing: the server has no list of the files, so nothing can be compared.
    files: Option<HashMap<String, Expected>>,
    documents: Cache<Document>,
    /// A file was different from the list.
    is_outdated: AtomicBool,
    until: Until,
}

impl Shared {
    /// Checks a skill of the list. `until` is the end of its own time, beside the one of the list.
    pub(super) fn new(
        setup: &Arc<Setup>,
        has_key: bool,
        skill: Listed,
        until: Until,
    ) -> Result<Self> {
        let limits = &setup.limits;
        let frontmatter = skill.frontmatter()?;
        let root = rules::root(&skill, frontmatter.name())?;
        let files = skill
            .files
            .map(|files| rules::files(&skill.uri, &root, files, limits));
        Ok(Self {
            setup: Arc::clone(setup),
            has_key,
            frontmatter,
            metadata: skill.metadata,
            files: files.transpose()?,
            uri: skill.uri,
            bytes: skill.bytes,
            root,
            documents: Cache::new(&setup.store, limits.resources, limits.bytes),
            is_outdated: AtomicBool::new(false),
            until,
        })
    }

    pub(super) fn uri(&self) -> &str {
        &self.uri
    }

    pub(super) const fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) const fn frontmatter(&self) -> &SkillFrontmatter {
        &self.frontmatter
    }

    /// True when the catalog must ask the server for this skill again.
    pub(super) fn is_old(&self) -> bool {
        self.is_outdated.load(Ordering::Acquire) || !is_fresh(self.until, self.setup.clock.now())
    }

    async fn document(&self, uri: &str, values: &Values) -> Result<Document> {
        let now = || self.setup.clock.now();
        let load = |old| self.load(uri, old, values);
        self.documents.get(uri, now, load).await
    }

    async fn load(
        &self,
        uri: &str,
        old: Option<Document>,
        values: &Values,
    ) -> Result<Entry<Document>> {
        let setup = &self.setup;
        // This cache decides what is fresh. A second one below it would give a wrong file again.
        let request = McpRequest::ReadResource {
            uri: uri.to_owned(),
            is_fresh: true,
            answers: None,
        };
        let server = setup.server.core();
        let answer = server.send(&request, "resource", uri, values).await?;
        let received = setup.clock.now();
        let terms = answer::terms("resources/read", &answer)?;
        setup.scope_of(terms.cache_scope, self.has_key, "resources/read")?;
        let document = Document::read(uri, &answer, setup.limits.bytes)?;
        let is_skill_file = uri == self.uri;
        if is_skill_file && document.text().is_none() {
            return Err(self.no_text());
        }
        let expected = self.files.as_ref().and_then(|files| files.get(uri));
        let Some(difference) = expected.and_then(|file| file.difference(&document)) else {
            if let Some(text) = document.text().filter(|_| is_skill_file) {
                self.check_metadata(text)?;
            }
            return Ok(Entry {
                bytes: document.as_bytes().len(),
                weight: document.weight(),
                value: document,
                until: until(received, setup.ttl_of(terms.ttl_ms)),
            });
        };
        self.is_outdated.store(true, Ordering::Release);
        // Safe in a log: `difference` is a word of this crate.
        warn!(
            skill = self.frontmatter.name(),
            "A file of a skill of an MCP server has a {difference} that differs from the list. The skill is loaded again before the next run."
        );
        // The old text still belongs to this version of the skill, and the server has no other one. So it stays while there is room.
        old.map(|old| Entry {
            bytes: old.as_bytes().len(),
            weight: old.weight(),
            value: old,
            until: None,
        })
        .ok_or_else(|| {
            wrong(format!(
                "Resource '{uri}' has a {difference} that differs from the resource manifest."
            ))
        })
    }

    /// The metadata of the list decided whether the skill is used. So the file must not say something else.
    fn check_metadata(&self, document: &str) -> Result<()> {
        let uri = &self.uri;
        let found = frontmatter::read(document).map_err(|reason| {
            let skill = self.frontmatter.name();
            // Safe in a log: `skill` is the name of the skill.
            error!(
                skill,
                "A SKILL.md of an MCP server has wrong metadata: {}",
                log_private(&reason)
            );
            wrong(format!(
                "SKILL.md resource '{uri}' contains invalid frontmatter: {reason}"
            ))
        })?;
        match compare::difference(&self.metadata, &found) {
            None => Ok(()),
            Some(place) => Err(wrong(format!(
                "SKILL.md resource '{uri}' has frontmatter that differs from the advertised metadata at JSON pointer '{place}'."
            ))),
        }
    }

    fn no_text(&self) -> agent_framework_core::types::Error {
        let uri = &self.uri;
        wrong(format!(
            "The MCP server returned no text content for SKILL.md resource '{uri}'."
        ))
    }
}

/// A skill for one person. The files are shared, the sign-in is not.
pub(super) struct CatalogSkill {
    pub(super) shared: Arc<Shared>,
    pub(super) values: Values,
}

impl CatalogSkill {
    async fn load(&self) -> Result<(Document, Arc<str>)> {
        let shared = &self.shared;
        let document = shared.document(&shared.uri, &self.values).await?;
        let text = Arc::clone(document.text().ok_or_else(|| shared.no_text())?);
        Ok((document, text))
    }

    async fn find(&self, name: &str) -> Result<Option<Arc<dyn SkillResource>>> {
        let shared = &self.shared;
        let Some(path) = name::safe(name).filter(|path| !rules::is_skill_file(path)) else {
            return Ok(None);
        };
        let uri = format!("{}{path}", shared.root);
        if let Some(files) = &shared.files
            && !files.contains_key(&uri)
        {
            return Ok(None);
        }
        match shared.document(&uri, &self.values).await {
            Ok(document) => {
                let name = name.to_owned();
                let server = shared.setup.server.clone();
                Ok(Some(Arc::new(Named {
                    name,
                    document,
                    server,
                })))
            }
            Err(error) if is_not_there(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Skill for CatalogSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.shared.frontmatter
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        Box::pin(async { Ok(self.load().await?.1) })
    }

    fn instructions<'a>(
        &'a self,
        context: Option<&'a ToolContext>,
    ) -> BoxFuture<'a, Result<Content>> {
        Box::pin(async move {
            let (document, text) = self.load().await?;
            let server = &self.shared.setup.server;
            guarded_text(server, document.label(), context, &text)
        })
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(self.find(name))
    }

    /// Without the files: the cache of the catalog has its own limit for them.
    fn held_bytes(&self) -> usize {
        self.shared.bytes
    }
}

/// It does not show the address and the values: they can have private data.
impl fmt::Debug for CatalogSkill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CatalogSkill")
            .field("name", &self.shared.frontmatter.name())
            .finish_non_exhaustive()
    }
}
