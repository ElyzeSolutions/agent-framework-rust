//! A skill whose text stays at the server until the model asks for it.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, ToolContext, ToolError, Values};
use agent_framework_skills::{Skill, SkillFrontmatter, SkillResource};
use tokio::sync::OnceCell;
use tracing::debug;

use super::{contents, name, read_if_there};
use crate::McpServer;

/// A skill of an MCP server. [`McpSkillsSource`](super::McpSkillsSource) finds them.
///
/// The text is loaded one time. A document is loaded each time the model reads it, over the connection that is open then.
pub struct McpSkill {
    server: McpServer,
    frontmatter: SkillFrontmatter,
    address: String,
    /// The address of the folder of the skill, with a `/` at its end.
    root: String,
    /// The person for whom the skill was found.
    values: Values,
    content: OnceCell<Arc<str>>,
}

impl McpSkill {
    /// A skill at an address, for example `skill://unit-converter/SKILL.md`. `values` are the values of the run: the
    /// [`Credentials`](crate::Credentials) of the server get them.
    #[must_use]
    pub fn new(
        server: McpServer,
        frontmatter: SkillFrontmatter,
        address: impl Into<String>,
        values: Values,
    ) -> Self {
        let address = address.into();
        Self {
            server,
            frontmatter,
            root: name::root(&address),
            address,
            values,
            content: OnceCell::new(),
        }
    }

    async fn load(&self) -> Result<Arc<str>> {
        let result = self.server.read_resource(&self.address, &self.values);
        let text = contents::text(&result.await?);
        if text.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "The MCP server returned no text content for the SKILL.md of the skill '{}'.",
                    self.frontmatter.name()
                ),
            ));
        }
        Ok(text.into())
    }

    async fn document(&self, name: &str) -> Result<Option<Arc<dyn SkillResource>>> {
        let Some(path) = name::safe(name) else {
            debug!("Rejecting the unsafe resource name {name:?}");
            return Ok(None);
        };
        let uri = format!("{}{path}", self.root);
        let Some(result) = read_if_there(&self.server, &uri, &self.values).await? else {
            return Ok(None);
        };
        let name = name.to_owned();
        Ok(Some(Arc::new(Document { name, result })))
    }
}

impl Skill for McpSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.frontmatter
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        Box::pin(async {
            let content = self.content.get_or_try_init(|| self.load()).await?;
            Ok(Arc::clone(content))
        })
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(self.document(name))
    }
}

/// It does not show the address and the values: they can have private data.
impl fmt::Debug for McpSkill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpSkill")
            .field("name", &self.frontmatter.name())
            .field("server", &self.server.name())
            .finish_non_exhaustive()
    }
}

/// A document that the server gave already.
struct Document {
    name: String,
    result: JsonMap,
}

impl SkillResource for Document {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, _context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        // Bytes win over a text next to them.
        let contents = match contents::blob(&self.result) {
            Some(Ok(blob)) => {
                let media_type = blob.media_type;
                let media_type = media_type.unwrap_or_else(|| "application/octet-stream".into());
                Ok(vec![Content::data(blob.bytes, media_type)])
            }
            Some(Err(error)) => {
                let text = "The MCP server returned a file that is no Base64.";
                Err(Error::new(ErrorKind::InvalidValue, text)
                    .with_source(error)
                    .into())
            }
            None => {
                let text = contents::text(&self.result);
                Ok((!text.is_empty())
                    .then(|| Content::text(text))
                    .into_iter()
                    .collect())
            }
        };
        Box::pin(std::future::ready(contents))
    }
}
