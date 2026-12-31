//! Tests that have no counterpart in the Python version.
#![cfg(test)]

mod cache;
mod code_skills;
mod file_access;
mod files;
mod marks;
mod prompt;
mod windows_access;

use agent_framework_core::types::Content;
use agent_framework_core::{ContextProvider, Tool, ToolContext, ToolError, Turn};
use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};
use serde_json::Value;

/// A skill in code without resources and scripts.
fn skill(name: &str, description: &str, instructions: &str) -> InlineSkill {
    InlineSkill::new(
        SkillFrontmatter::new(name, description).unwrap(),
        instructions,
    )
}

fn text(output: &[Content]) -> String {
    let texts = output.iter().map(|content| content.as_text().unwrap());
    texts.collect()
}

/// One run with this provider.
async fn turn(provider: &SkillsProvider) -> Turn {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    turn
}

/// Calls a tool of the run as the loop does.
async fn call(
    turn: &Turn,
    name: &str,
    arguments: Value,
    context: ToolContext,
) -> Result<Vec<Content>, ToolError> {
    let is_it = |tool: &&Tool| tool.name() == name;
    let tool = turn.tools.iter().find(is_it).unwrap();
    let Value::Object(arguments) = arguments else {
        panic!("the arguments of a tool are an object");
    };
    tool.invoke(arguments, context).await
}
