//! Skills and calls that several tests need.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::Content;
use agent_framework_core::{BoxFuture, ContextProvider, Tool, ToolContext, ToolError, Turn};
use agent_framework_skills::{
    InlineSkill, InlineSkillResource, InlineSkillScript, Skill, SkillFrontmatter, SkillsProvider,
    SkillsSource, SkillsSourceContext,
};
use serde_json::Value;

pub type Output = Result<Vec<Content>, ToolError>;

/// A skill in code without resources and scripts.
pub fn skill(name: &str) -> InlineSkill {
    let frontmatter = SkillFrontmatter::new(name, "A valid skill.").unwrap();
    InlineSkill::new(frontmatter, "Instructions.")
}

pub fn resource(name: &str) -> InlineSkillResource {
    InlineSkillResource::text(name, "value").unwrap()
}

/// A script without arguments.
pub fn script(name: &str) -> InlineSkillScript {
    InlineSkillScript::without_arguments(name, |_| std::future::ready("ok")).unwrap()
}

/// The text of an output that is no error.
pub fn text(output: Output) -> String {
    let output = output.unwrap();
    let texts = output.iter().map(|content| content.as_text().unwrap());
    texts.collect()
}

/// What the provider adds to one run.
pub async fn turn(provider: &SkillsProvider) -> Turn {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    turn
}

pub fn tool_names(turn: &Turn) -> Vec<&str> {
    turn.tools.iter().map(Tool::name).collect()
}

/// Calls a tool of the run as the loop does.
pub async fn call(turn: &Turn, name: &str, arguments: Value) -> Output {
    let tool = turn.tools.iter().find(|tool| tool.name() == name).unwrap();
    let Value::Object(arguments) = arguments else {
        panic!("the arguments of a tool are an object");
    };
    tool.invoke(arguments, ToolContext::default()).await
}

/// A source that counts how often somebody asks it.
pub struct CountingSource {
    pub calls: Arc<AtomicUsize>,
    pub skills: Vec<Arc<dyn Skill>>,
}

impl SkillsSource for CountingSource {
    fn skills<'a>(
        &'a self,
        _: &'a SkillsSourceContext,
    ) -> BoxFuture<'a, agent_framework_core::types::Result<Vec<Arc<dyn Skill>>>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::ready(Ok(self.skills.clone())))
    }
}
