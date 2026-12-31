//! Draws a workflow as text for Graphviz or Mermaid, or as a picture.
//!
//! - `plan`: what there is to draw, also inside of workflows in the workflow.
//! - `names`: a name for each node that no other node has.
//! - `dot`, `mermaid`: the two languages.
//! - `picture`: the program of Graphviz.

mod dot;
mod mermaid;
mod names;
mod picture;
mod plan;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use agent_framework_core::types::Result;

pub use picture::DrawingFormat;
use plan::Level;

use crate::Workflow;

/// Draws a [`Workflow`]. A workflow inside of it is a box around its executors.
///
/// ```
/// # use agent_framework_core::types::Result;
/// # use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
/// # fn main() -> Result<()> {
/// # let handler = |text: String, ctx: Context<String, String>| async move {
/// #     ctx.send(text);
/// #     Ok(())
/// # };
/// # let (write, review) = (Executor::function("write", handler)?, Executor::function("review", handler)?);
/// let workflow = WorkflowBuilder::new(&write).edge(&write, &review).build()?;
/// assert!(workflow.drawing().to_mermaid().contains("write --> review;"));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
#[must_use = "a drawing does nothing before you ask for its text or its file"]
pub struct WorkflowDrawing<'a> {
    workflow: &'a Workflow,
    internal: bool,
    program: OsString,
}

impl Workflow {
    /// Draws this workflow.
    pub fn drawing(&self) -> WorkflowDrawing<'_> {
        WorkflowDrawing {
            workflow: self,
            internal: false,
            program: "dot".into(),
        }
    }
}

impl WorkflowDrawing<'_> {
    /// Also draws the way from the outside into each executor.
    pub const fn internal_edges(mut self) -> Self {
        self.internal = true;
        self
    }

    /// The program `dot` of Graphviz, when it is not on the search path.
    pub fn graphviz(mut self, program: impl Into<OsString>) -> Self {
        self.program = program.into();
        self
    }

    /// The text for Graphviz.
    #[must_use]
    pub fn to_dot(&self) -> String {
        dot::write(&Level::of(self.workflow.graph(), self.internal))
    }

    /// The text for Mermaid.
    #[must_use]
    pub fn to_mermaid(&self) -> String {
        mermaid::write(&Level::of(self.workflow.graph(), self.internal))
    }

    /// Writes a file and gives its path. A path without an extension gets the one of the format.
    ///
    /// All formats but [`DrawingFormat::Dot`] need the program of Graphviz. The call waits for it, so an async program calls this in
    /// `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// - The extension of the path belongs to another format.
    /// - Graphviz is not installed, or it failed.
    /// - The file cannot be written.
    pub fn save(&self, format: DrawingFormat, path: impl AsRef<Path>) -> Result<PathBuf> {
        let path = picture::path(format, path.as_ref())?;
        picture::save(format, &path, &self.to_dot(), &self.program)?;
        Ok(path)
    }
}
