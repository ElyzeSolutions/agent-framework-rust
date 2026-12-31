//! A script in a file.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, IntoToolOutput, ToolContext, ToolError};
use serde_json::{Value, json};

use super::access::{Folder, read_text};
use super::{FileSkill, blocking};
use crate::frontmatter::invalid;
use crate::{Skill, SkillScript};

/// One run of a script in a file.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FileScriptCall {
    /// The skill of the script.
    pub skill: FileSkill,
    /// The script.
    pub script: FileSkillScript,
    /// What the model wrote, without any check. The model is asked for a list of texts, as on a command line, but it can write another
    /// JSON value. `null` is nothing.
    pub arguments: Value,
    /// The context of the tool call, with the values of the program. The model cannot write them.
    pub context: ToolContext,
}

/// Runs the scripts of file skills. The framework itself starts no process: the program decides where and with which rights a script runs.
///
/// Each async function with a [`FileScriptCall`] is a runner.
///
/// The file is checked before each run. A runner that then starts a process with [`FileSkillScript::path`] opens the file one more time,
/// and somebody who can write into the folder can exchange it in between. A runner that takes the code of
/// [`FileSkillScript::source`] has no such gap.
pub trait SkillScriptRunner: Send + Sync {
    /// Runs one script.
    fn run(&self, call: FileScriptCall) -> BoxFuture<'_, Result<Vec<Content>, ToolError>>;
}

impl<F, B> SkillScriptRunner for F
where
    F: Fn(FileScriptCall) -> B + Send + Sync,
    B: Future<Output: IntoToolOutput> + Send + 'static,
{
    fn run(&self, call: FileScriptCall) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        let output = self(call);
        Box::pin(async move { output.await.into_tool_output() })
    }
}

/// A script in a file. A [`SkillScriptRunner`] of the program runs it.
#[derive(Clone)]
pub struct FileSkillScript {
    name: String,
    description: Option<String>,
    path: PathBuf,
    folder: Option<Folder>,
    runner: Option<Arc<dyn SkillScriptRunner>>,
}

impl FileSkillScript {
    /// A script with its name for the model and its absolute path.
    ///
    /// The path is not checked before a run until you set the folder with [`within`](Self::within).
    ///
    /// # Errors
    ///
    /// The name is blank, or the path is empty or relative.
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>) -> Result<Self> {
        let (name, path) = (name.into(), path.into());
        if name.trim().is_empty() {
            return Err(invalid("Script name cannot be empty."));
        }
        if path.to_str().is_some_and(|path| path.trim().is_empty()) {
            return Err(invalid("full_path cannot be empty."));
        }
        if !path.is_absolute() {
            return Err(invalid(format!(
                "full_path must be an absolute path, got: '{}'",
                path.display()
            )));
        }
        Ok(Self {
            name,
            description: None,
            path,
            folder: None,
            runner: None,
        })
    }

    /// Says what the script does.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets who runs the script.
    #[must_use]
    pub fn with_runner(self, runner: impl SkillScriptRunner + 'static) -> Self {
        self.run_by(Some(Arc::new(runner)))
    }

    pub(super) fn run_by(mut self, runner: Option<Arc<dyn SkillScriptRunner>>) -> Self {
        self.runner = runner;
        self
    }

    /// Checks before each run that the file is in the folder of the skill and that no link is on the way from the trusted root to it.
    /// The root itself may be a link.
    ///
    /// # Errors
    ///
    /// A path is relative, or the folder of the skill is not below the root.
    pub fn within(mut self, trusted_root: &Path, skill_folder: &Path) -> Result<Self> {
        self.folder = Some(Folder::below(trusted_root, skill_folder)?);
        Ok(self)
    }

    pub(super) fn inside(mut self, folder: Folder) -> Self {
        self.folder = Some(folder);
        self
    }

    /// The absolute path of the file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the code of the script. The check of the path and the reading use the same open file.
    ///
    /// # Errors
    ///
    /// The file is missing, is no UTF-8, is outside of the folder of the skill, or has a link in its path.
    pub async fn source(&self) -> Result<String> {
        let script = self.clone();
        blocking(move || {
            let file = match &script.folder {
                Some(folder) => folder.open(&script.path, "Script", &script.name)?,
                None => std::fs::File::open(&script.path).map_err(|error| {
                    let text = format!("Script file '{}' cannot be read: {error}", script.name);
                    Error::new(ErrorKind::Storage, text).with_source(error)
                })?,
            };
            read_text(file, "Script", &script.name)
        })
        .await
    }

    async fn check(&self) -> Result<()> {
        let Some(folder) = self.folder.clone() else {
            return Ok(());
        };
        let (path, name) = (self.path.clone(), self.name.clone());
        blocking(move || folder.open(&path, "Script", &name).map(drop)).await
    }
}

impl SkillScript for FileSkillScript {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Always a list of texts, as on a command line.
    fn parameters_schema(&self) -> Option<&Value> {
        static SCHEMA: LazyLock<Value> =
            LazyLock::new(|| json!({"type": "array", "items": {"type": "string"}}));
        Some(&SCHEMA)
    }

    fn run<'a>(
        &'a self,
        skill: &'a dyn Skill,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let name = &self.name;
            let Some(skill) = skill.as_file_skill() else {
                let owner = skill.frontmatter().name();
                let text = format!(
                    "File-based script '{name}' requires a FileSkill but '{owner}' is another kind of skill."
                );
                return Err(ToolError::Failed(Error::new(ErrorKind::InvalidType, text)));
            };
            let Some(runner) = &self.runner else {
                return Err(ToolError::Failed(invalid(format!(
                    "Script '{name}' requires a runner. Provide a script_runner for file-based scripts."
                ))));
            };
            self.check().await.map_err(ToolError::Failed)?;
            let call = FileScriptCall {
                skill: skill.clone(),
                script: self.clone(),
                arguments,
                context,
            };
            runner.run(call).await
        })
    }
}

impl fmt::Debug for FileSkillScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FileSkillScript({})", self.name)
    }
}
