//! A document of a file skill.

use std::path::PathBuf;

use agent_framework_core::types::Content;
use agent_framework_core::{BoxFuture, ToolContext, ToolError};

use super::access::{Folder, read_text};
use super::blocking;
use crate::SkillResource;

/// Reads the file again for each call, so the model sees changes.
pub(super) struct FileSkillResource {
    pub(super) folder: Folder,
    pub(super) path: PathBuf,
    pub(super) name: String,
}

impl SkillResource for FileSkillResource {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, _: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        let (folder, path, name) = (self.folder.clone(), self.path.clone(), self.name.clone());
        Box::pin(async move {
            let read = move || {
                let file = folder.open(&path, "Resource", &name)?;
                read_text(file, "Resource", &name)
            };
            let text = blocking(read).await.map_err(ToolError::Failed)?;
            Ok(vec![Content::text(text)])
        })
    }
}
