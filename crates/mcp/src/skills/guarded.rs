//! A skill from an archive of a server with a guard. The archive has one security label, and it counts for each of its files.

use std::sync::Arc;

use agent_framework_core::types::{Content, Result};
use agent_framework_core::{BoxFuture, ToolContext, ToolError};
use agent_framework_skills::{FileSkill, Skill, SkillFrontmatter, SkillResource};
use serde_json::Value;

use super::{guarded, guarded_text};
use crate::McpServer;

#[derive(Clone)]
struct Source {
    server: McpServer,
    label: Option<Value>,
}

pub(super) struct Guarded {
    skill: FileSkill,
    source: Source,
}

impl Guarded {
    pub(super) fn new(server: McpServer, skill: FileSkill, label: Option<Value>) -> Self {
        let source = Source { server, label };
        Self { skill, source }
    }
}

impl Skill for Guarded {
    fn frontmatter(&self) -> &SkillFrontmatter {
        self.skill.frontmatter()
    }

    fn content(&self) -> BoxFuture<'_, Result<Arc<str>>> {
        self.skill.content()
    }

    fn instructions<'a>(
        &'a self,
        context: Option<&'a ToolContext>,
    ) -> BoxFuture<'a, Result<Content>> {
        Box::pin(async move {
            let text = self.skill.content().await?;
            let Source { server, label } = &self.source;
            guarded_text(server, label.as_ref(), context, &text)
        })
    }

    fn resource<'a>(
        &'a self,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn SkillResource>>>> {
        Box::pin(async move {
            let resource = self.skill.resource(name).await?;
            Ok(resource.map(|resource| -> Arc<dyn SkillResource> {
                let source = self.source.clone();
                Arc::new(File { resource, source })
            }))
        })
    }

    fn held_bytes(&self) -> usize {
        self.skill.held_bytes()
    }

    fn as_file_skill(&self) -> Option<&FileSkill> {
        Some(&self.skill)
    }
}

/// A file of the archive.
struct File {
    resource: Arc<dyn SkillResource>,
    source: Source,
}

impl SkillResource for File {
    fn name(&self) -> &str {
        self.resource.name()
    }

    fn description(&self) -> Option<&str> {
        self.resource.description()
    }

    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let contents = self.resource.read(context.clone()).await?;
            let Source { server, label } = &self.source;
            Ok(guarded(server, label.as_ref(), Some(&context), contents)?)
        })
    }
}
