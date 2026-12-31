//! Tests that have no counterpart in the Python version.
#![cfg(test)]

mod cache;
mod code_skills;
mod file_access;
mod files;
mod gate;
mod limit;
#[path = "../core/logs.rs"]
mod logs;
mod marks;
mod preload;
mod prompt;
mod windows_access;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{ContextProvider, Tool, ToolContext, ToolError, Turn};
use agent_framework_skills::{InlineSkill, SKILL_CONTEXT_NAME, SkillFrontmatter, SkillsProvider};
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

/// A finished call of a tool with this result. With a skill, the result has its mark.
fn finished(call_id: &str, tool: &str, text: &str, skill: Option<&str>) -> [Message; 2] {
    let call = Content::function_call(call_id, tool, Value::Null.to_string());
    let mut result = Content::function_result(call_id, text);
    if let Some(skill) = skill {
        result = result.with_property(SKILL_CONTEXT_NAME, skill);
    }
    [
        Message::new(Role::ASSISTANT, vec![call]),
        Message::tool(vec![result]),
    ]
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
