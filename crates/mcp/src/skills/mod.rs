//! Skills that an MCP server has: instructions and documents that an agent loads when it needs them.
//!
//! The server lists them in the resource `skill://index.json`. It decides what goes to the model, so connect only a server that you
//! trust. No code of a server runs here: a script in an archive is never a script of the skill.

mod archive;
mod catalog;
mod contents;
mod guarded;
mod index;
mod loader;
mod name;
mod reason;
mod skill;

pub use catalog::{CatalogCache, CatalogLimits, CatalogParts, McpSkillCatalog};
pub use skill::McpSkill;

use std::sync::Arc;

use agent_framework_core::telemetry::{Telemetry, features, log_text, mark_feature_used};
use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ToolContext, Values};
use agent_framework_skills::{
    FileSkillsSource, Skill, SkillFrontmatter, SkillsSource, SkillsSourceContext,
};
use tracing::{debug, info, warn};

use self::guarded::Guarded;
use self::index::{Entry, Index};
use self::loader::Limits;
use crate::{McpError, McpServer, ServerAnswer};

const INDEX: &str = "skill://index.json";

/// The code of an older protocol for a resource that is not there.
const RESOURCE_NOT_FOUND: i64 = -32002;
/// The code for a wrong parameter. With the address as its data it says that the resource is not there.
const INVALID_PARAMS: i64 = -32602;

/// Finds the skills of an MCP server.
///
/// An entry with the type `skill-md` is the address of a `SKILL.md`: the text is loaded when the model asks for it. An entry with the type
/// `archive` is the address of a ZIP file, which is loaded and unpacked in memory at once. A wrong entry is left out with a line in the
/// log.
///
/// The source asks the server for each run. Put a [`CachingSkillsSource`](agent_framework_skills::CachingSkillsSource) around it. A
/// skill keeps the [`Values`] of the run that found it, because it needs the sign-in of this person later. So a cache for a server with
/// [`Credentials`](crate::Credentials) needs a key for each person; without one it keeps nothing.
#[derive(Clone)]
pub struct McpSkillsSource {
    server: McpServer,
    limits: Limits,
}

impl McpSkillsSource {
    /// The skills of this server. The tools of the same server can be in use too.
    #[must_use]
    pub fn new(server: McpServer) -> Self {
        let extensions = FileSkillsSource::RESOURCE_EXTENSIONS;
        Self {
            server,
            limits: Limits {
                extensions: extensions.map(str::to_owned).to_vec(),
                depth: FileSkillsSource::SEARCH_DEPTH,
                files: 20,
                archive_bytes: 1024 * 1024,
                unpacked_bytes: 1024 * 1024,
            },
        }
    }

    /// Which files of an archive are documents, for example `.md`. The other files are left out.
    #[must_use]
    pub fn archive_extensions<E: AsRef<str>>(
        mut self,
        extensions: impl IntoIterator<Item = E>,
    ) -> Self {
        let extensions = extensions.into_iter();
        self.limits.extensions = extensions
            .map(|extension| extension.as_ref().to_lowercase())
            .collect();
        self
    }

    /// How many levels of folders of an archive have documents. 1 is only the folder of the `SKILL.md`. The default is 2.
    ///
    /// # Errors
    ///
    /// The number is 0.
    pub fn archive_depth(mut self, depth: usize) -> Result<Self> {
        if depth == 0 {
            let text = "archive_depth must be >= 1, got 0";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        self.limits.depth = depth;
        Ok(self)
    }

    /// The most files of one archive. An archive with more is left out. The default is 20.
    #[must_use]
    pub const fn max_archive_files(mut self, limit: usize) -> Self {
        self.limits.files = limit;
        self
    }

    /// The most bytes of one archive as the server sends it. A larger one is left out. The default is 1 MiB.
    #[must_use]
    pub const fn max_archive_bytes(mut self, limit: usize) -> Self {
        self.limits.archive_bytes = limit;
        self
    }

    /// The most bytes of all files of one archive after unpacking. A larger one is left out. The default is 1 MiB.
    #[must_use]
    pub const fn max_unpacked_bytes(mut self, limit: usize) -> Self {
        self.limits.unpacked_bytes = limit;
        self
    }

    async fn find(&self, values: &Values) -> Result<Vec<Arc<dyn Skill>>> {
        mark_feature_used(features::MCP_SKILLS_SOURCE);
        let index = self.index(values).await?;
        let mut skills: Vec<Arc<dyn Skill>> = Vec::new();
        for entry in index.of_type("skill-md") {
            if let Some(skill) = self.skill(entry, values) {
                skills.push(Arc::new(skill));
            }
        }
        for entry in index.of_type("archive") {
            let is_known = |name: &str| {
                let mut archives = skills
                    .iter()
                    .filter(|skill| skill.as_file_skill().is_some());
                archives.any(|skill| skill.frontmatter().name() == name)
            };
            let archive = loader::load(&self.server, &self.limits, entry, values).await?;
            let Some((skill, label)) = archive else {
                continue;
            };
            if is_known(skill.frontmatter().name()) {
                warn!(
                    "Duplicate archive skill name '{}': the first one stays",
                    skill.frontmatter().name()
                );
                continue;
            }
            skills.push(if self.server.core().settings.guard.is_some() {
                Arc::new(Guarded::new(self.server.clone(), skill, label))
            } else {
                Arc::new(skill)
            });
        }
        info!(
            server = self.server.name(),
            "Loaded {} skills from an MCP server",
            skills.len()
        );
        Ok(skills)
    }

    /// The list of the server. A server without a list has no skills.
    async fn index(&self, values: &Values) -> Result<Index> {
        let server = self.server.name();
        let Some(result) = read_if_there(&self.server, INDEX, values).await? else {
            debug!(server, "the MCP server has no list of skills");
            return Ok(Index::default());
        };
        let text = contents::text(&result);
        if text.is_empty() {
            debug!(server, "the list of skills of the MCP server has no text");
            return Ok(Index::default());
        }
        Ok(Index::parse(&text).unwrap_or_else(|reason| {
            let reason = reason.log_text(Telemetry::of(values));
            // Safe in a log: `reason` has the words of the server only when the switch for private data is on.
            warn!(server, "Failed to parse {INDEX}: {reason}");
            Index::default()
        }))
    }

    fn skill(&self, entry: &Entry, values: &Values) -> Option<McpSkill> {
        let name = entry.name.as_deref()?;
        let (Some(description), Some(url)) = (&entry.description, &entry.url) else {
            debug!("Skipping skill '{name}': it has no description or no address");
            return None;
        };
        match SkillFrontmatter::new(name, description) {
            Ok(frontmatter) => Some(McpSkill::new(
                self.server.clone(),
                frontmatter,
                url,
                values.clone(),
            )),
            Err(error) => {
                debug!("Skipping skill '{name}': {}", log_text(&error));
                None
            }
        }
    }
}

impl SkillsSource for McpSkillsSource {
    fn skills<'a>(
        &'a self,
        context: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn Skill>>>> {
        Box::pin(async {
            let (core, values) = (self.server.core(), &context.values);
            // As for the other lists, the connection does not take the time of the list.
            core.open(&core.connection(values).await?).await?;
            core.in_discovery_time(self.find(values)).await
        })
    }

    /// A skill reads with the sign-in of the run that found it.
    fn is_personal(&self) -> bool {
        self.server.core().settings.credentials.is_some()
    }
}

/// Shows the guard of the server the contents of a file of a skill.
fn guarded(
    server: &McpServer,
    label: Option<&serde_json::Value>,
    context: Option<&ToolContext>,
    contents: Vec<Content>,
) -> Result<Vec<Content>> {
    let answer = ServerAnswer {
        context,
        remote: None,
        label,
    };
    server.core().settings.guarded(answer, Ok(contents))
}

/// The same for the text of a skill.
fn guarded_text(
    server: &McpServer,
    label: Option<&serde_json::Value>,
    context: Option<&ToolContext>,
    text: &str,
) -> Result<Content> {
    let contents = guarded(server, label, context, vec![Content::text(text)])?;
    let mut contents = contents.into_iter();
    contents
        .next()
        .filter(|_| contents.len() == 0)
        .ok_or_else(|| {
            let text = "The guard of an MCP server must keep the text of a skill as one content.";
            Error::new(ErrorKind::InvalidValue, text)
        })
}

/// Reads a resource. `None`: the server says that it does not have it.
///
/// Each other failure is an error. A sign-in that ended must not look like a server without skills.
async fn read_if_there(
    server: &McpServer,
    uri: &str,
    values: &Values,
) -> Result<Option<agent_framework_core::types::JsonMap>> {
    match server.read_resource(uri, values).await {
        Ok(result) => Ok(Some(result)),
        Err(error) if is_not_there(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_not_there(error: &Error) -> bool {
    let Some(McpError::Rpc { code, data, .. }) = error.downcast_ref() else {
        return false;
    };
    let names_only_the_address = || {
        let data = data.as_ref().and_then(serde_json::Value::as_object);
        data.is_some_and(|data| {
            data.len() == 1 && data.get("uri").is_some_and(serde_json::Value::is_string)
        })
    };
    match *code {
        RESOURCE_NOT_FOUND | crate::error::METHOD_NOT_FOUND => true,
        INVALID_PARAMS => names_only_the_address(),
        _ => false,
    }
}
