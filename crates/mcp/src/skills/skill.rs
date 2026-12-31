//! A skill whose text stays at the server until the model asks for it.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, ToolContext, ToolError, Values};
use agent_framework_skills::{Skill, SkillFrontmatter, SkillResource};
use serde_json::Value;
use tokio::sync::OnceCell;
use tracing::debug;

use super::{contents, guarded, guarded_text, name, read_if_there};
use crate::McpServer;
use crate::result::label_of;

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
    content: OnceCell<Text>,
}

/// The text of the `SKILL.md`, and the security label that the server gave it.
type Text = (Arc<str>, Option<Value>);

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

    async fn text(&self) -> Result<&Text> {
        self.content.get_or_try_init(|| self.load()).await
    }

    async fn load(&self) -> Result<Text> {
        let result = self.server.read_resource(&self.address, &self.values);
        let result = result.await?;
        let text = contents::text(&result);
        if text.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "The MCP server returned no text content for the SKILL.md of the skill '{}'.",
                    self.frontmatter.name()
                ),
            ));
        }
        Ok((text.into(), label_of(&result)))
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
        let server = self.server.clone();
        Ok(Some(Arc::new(Document {
            name,
            result,
            server,
        })))
    }
}

impl Skill for McpSkill {
    fn frontmatter(&self) -> &SkillFrontmatter {
        &self.frontmatter
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        Box::pin(async {
            let (text, _) = self.text().await?;
            Ok(Arc::clone(text))
        })
    }

    fn instructions<'a>(
        &'a self,
        context: Option<&'a ToolContext>,
    ) -> BoxFuture<'a, Result<Content>> {
        Box::pin(async move {
            let (text, label) = self.text().await?;
            guarded_text(&self.server, label.as_ref(), context, text)
        })
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(self.document(name))
    }

    /// The text counts from the moment when it is loaded.
    fn held_bytes(&self) -> usize {
        let text = self.content.get().map_or(0, |(text, _)| text.len());
        self.frontmatter.held_bytes() + self.address.len() + self.root.len() + text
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
    server: McpServer,
}

impl SkillResource for Document {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        // Bytes win over a text next to them.
        let contents: Result<_> = match contents::blob(&self.result) {
            Some(Ok(blob)) => {
                let media_type = blob.media_type;
                let media_type = media_type.unwrap_or_else(|| "application/octet-stream".into());
                Ok(vec![Content::data(blob.bytes, media_type)])
            }
            Some(Err(error)) => {
                let text = "The MCP server returned a file that is no Base64.";
                Err(Error::new(ErrorKind::InvalidValue, text).with_source(error))
            }
            None => {
                let text = contents::text(&self.result);
                Ok((!text.is_empty())
                    .then(|| Content::text(text))
                    .into_iter()
                    .collect())
            }
        };
        let label = label_of(&self.result);
        let contents = contents
            .and_then(|contents| guarded(&self.server, label.as_ref(), Some(&context), contents));
        Box::pin(std::future::ready(contents.map_err(ToolError::from)))
    }
}
