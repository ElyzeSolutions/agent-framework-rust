//! Code of a skill that the model can run.

mod inline;
mod parser;

use std::sync::Arc;

use agent_framework_core::types::{Content, Result};
use agent_framework_core::{BoxFuture, ToolContext, ToolError};
use serde_json::Value;

pub use inline::InlineSkillScript;
pub use parser::ArgumentParser;

use crate::Skill;

/// Something that the model can run after it loaded the skill.
pub trait SkillScript: Send + Sync {
    /// The name for the model.
    fn name(&self) -> &str;

    /// What the script does.
    fn description(&self) -> Option<&str> {
        None
    }

    /// The JSON schema of the arguments, for the text of the skill. None: the text says nothing about arguments.
    fn parameters_schema(&self) -> Option<&Value> {
        None
    }

    /// Runs the script one time.
    ///
    /// `arguments` is what the model wrote, without any check: an object, a list, another JSON value, or `null` for nothing. The
    /// values of the program are in the context. The two never mix, so the model cannot write a value of the program.
    fn run<'a>(
        &'a self,
        skill: &'a dyn Skill,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: SkillScript + ?Sized> SkillScript for Arc<T> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn description(&self) -> Option<&str> {
        (**self).description()
    }

    fn parameters_schema(&self) -> Option<&Value> {
        (**self).parameters_schema()
    }

    fn run<'a>(
        &'a self,
        skill: &'a dyn Skill,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
        (**self).run(skill, arguments, context)
    }
}
