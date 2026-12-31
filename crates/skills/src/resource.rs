//! Documents and data of a skill.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Content, Result};
use agent_framework_core::{BoxFuture, IntoToolOutput, ToolContext, ToolError};

use crate::frontmatter::invalid;

/// Something that the model can read after it loaded the skill: a document, a table, or data that is made at that moment.
pub trait SkillResource: Send + Sync {
    /// The name for the model, for example `style-guide` or `references/FAQ.md`.
    fn name(&self) -> &str;

    /// What the resource holds.
    fn description(&self) -> Option<&str> {
        None
    }

    /// The bytes that the resource holds in memory now, see [`Skill::held_bytes`](crate::Skill::held_bytes). The default is only the name
    /// and the description.
    fn held_bytes(&self) -> usize {
        self.name().len() + self.description().map_or(0, str::len)
    }

    /// Reads the resource. The context is the one of the tool call: it holds the values of the program and the session, and never
    /// arguments of the model.
    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: SkillResource + ?Sized> SkillResource for Arc<T> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn description(&self) -> Option<&str> {
        (**self).description()
    }

    fn held_bytes(&self) -> usize {
        (**self).held_bytes()
    }

    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        (**self).read(context)
    }
}

type Read =
    dyn Fn(ToolContext) -> BoxFuture<'static, Result<Vec<Content>, ToolError>> + Send + Sync;

#[derive(Clone)]
enum Body {
    Text(Arc<str>),
    Function(Arc<Read>),
}

/// A resource in code: a text, or an async function that makes the data for each read.
#[derive(Clone)]
pub struct InlineSkillResource {
    name: String,
    description: Option<String>,
    body: Body,
}

impl InlineSkillResource {
    /// A resource with a fixed text.
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn text(name: impl Into<String>, text: impl Into<Arc<str>>) -> Result<Self> {
        Self::of(name.into(), Body::Text(text.into()))
    }

    /// A resource of an async function. The function runs for each read, and gets the context of the tool call.
    ///
    /// ```
    /// use agent_framework_core::ToolContext;
    /// use agent_framework_skills::InlineSkillResource;
    ///
    /// let rates = InlineSkillResource::new("rates", async |_: ToolContext| "1 mile = 1.609 km")?;
    /// # Ok::<(), agent_framework_core::types::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn new<F, B>(name: impl Into<String>, read: F) -> Result<Self>
    where
        F: Fn(ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        let read = move |context| -> BoxFuture<'static, Result<Vec<Content>, ToolError>> {
            let data = read(context);
            Box::pin(async move { data.await.into_tool_output() })
        };
        Self::of(name.into(), Body::Function(Arc::new(read)))
    }

    fn of(name: String, body: Body) -> Result<Self> {
        if name.trim().is_empty() {
            return Err(invalid("Resource name cannot be empty."));
        }
        Ok(Self {
            name,
            description: None,
            body,
        })
    }

    /// Says what the resource holds.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

impl SkillResource for InlineSkillResource {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn held_bytes(&self) -> usize {
        let text = match &self.body {
            Body::Text(text) => text.len(),
            Body::Function(_) => 0,
        };
        self.name.len() + self.description.as_ref().map_or(0, String::len) + text
    }

    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        match &self.body {
            Body::Text(text) => {
                Box::pin(std::future::ready(Ok(vec![Content::text(text.as_ref())])))
            }
            Body::Function(read) => read(context),
        }
    }
}

impl fmt::Debug for InlineSkillResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "InlineSkillResource({})", self.name)
    }
}
