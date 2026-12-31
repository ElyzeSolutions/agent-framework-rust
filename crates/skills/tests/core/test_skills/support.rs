//! Skills, providers and calls that many tests need.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error};
use agent_framework_core::{AgentInfo, Values};
use agent_framework_core::{ContextProvider, Instructions, Tool, ToolContext, ToolError, Turn};
use agent_framework_skills::{
    InlineSkill, InlineSkillResource, InlineSkillScript, Skill, SkillFrontmatter, SkillScript,
    SkillsProvider, SkillsSourceContext,
};
use serde_json::{Value, json};

pub type Output = Result<Vec<Content>, ToolError>;

pub fn frontmatter(name: &str, description: &str) -> SkillFrontmatter {
    SkillFrontmatter::new(name, description).unwrap()
}

/// A skill in code without resources and scripts.
pub fn skill(name: &str, description: &str, instructions: &str) -> InlineSkill {
    InlineSkill::new(frontmatter(name, description), instructions)
}

/// The skill of most tests.
pub fn my_skill() -> InlineSkill {
    skill("my-skill", "test", "body")
}

pub fn document(name: &str, text: &str) -> InlineSkillResource {
    InlineSkillResource::text(name, text).unwrap()
}

/// A script without arguments that gives this text.
pub fn says(name: &str, text: &'static str) -> InlineSkillScript {
    InlineSkillScript::without_arguments(name, move |_| std::future::ready(text)).unwrap()
}

/// The context of a call with these JSON values of the program.
pub fn host(values: Value) -> ToolContext {
    let Value::Object(values) = values else {
        panic!("the values of the program are an object");
    };
    let mut context = ToolContext::default();
    context.values.all_json_mut().extend(values);
    context
}

pub fn asks(agent: &str) -> SkillsSourceContext {
    SkillsSourceContext {
        agent: AgentInfo {
            name: Some(agent.into()),
            ..AgentInfo::default()
        },
        session: None,
        values: Values::new(),
    }
}

pub fn text(output: &[Content]) -> String {
    output
        .iter()
        .map(|content| content.as_text().unwrap())
        .collect()
}

/// The text of a call that ended well.
pub fn said(output: Output) -> String {
    text(&output.unwrap())
}

/// The error of a call that failed.
pub fn failed(output: Output) -> Error {
    match output {
        Err(ToolError::Failed(error)) => error,
        other => panic!("the call did not fail: {other:?}"),
    }
}

pub async fn content(skill: &impl Skill) -> Arc<str> {
    skill.content().await.unwrap()
}

/// Runs a script of its own, not through a provider.
pub async fn run(script: &impl SkillScript, arguments: Value) -> Output {
    let skill = skill("s", "d", "c");
    script.run(&skill, arguments, ToolContext::default()).await
}

/// What a provider added to one run.
pub struct Ready {
    pub prompt: Option<String>,
    pub tools: Vec<Tool>,
}

pub async fn ready(provider: &SkillsProvider) -> Ready {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    let mut prompts = turn.instructions.into_iter().map(|part| match part {
        Instructions::Text(text) => text,
        Instructions::Parts(_) => panic!("the prompt is a text"),
    });
    let prompt = prompts.next();
    assert!(prompts.next().is_none(), "one prompt at most");
    Ready {
        prompt,
        tools: turn.tools,
    }
}

/// A provider with one skill, after its start.
pub async fn ready_with(skill: InlineSkill) -> Ready {
    ready(&SkillsProvider::new([skill])).await
}

impl Ready {
    pub fn prompt(&self) -> &str {
        self.prompt.as_deref().unwrap()
    }

    /// The names of the skills, as the model reads them.
    pub fn skills(&self) -> Vec<&str> {
        let prompt = self.prompt.as_deref().unwrap_or_default();
        let names = prompt.split("<name>").skip(1);
        names
            .map(|rest| rest.split_once("</name>").unwrap().0)
            .collect()
    }

    pub fn tool_names(&self) -> Vec<&str> {
        self.tools.iter().map(Tool::name).collect()
    }

    pub fn tool(&self, name: &str) -> &Tool {
        self.tools.iter().find(|tool| tool.name() == name).unwrap()
    }

    /// Calls a tool as the loop does: it checks the arguments first.
    pub async fn call(&self, tool: &str, arguments: Value, context: ToolContext) -> Output {
        let Value::Object(arguments) = arguments else {
            panic!("the arguments of a tool are an object");
        };
        self.tool(tool).invoke(arguments, context).await
    }

    pub async fn load(&self, skill: &str) -> Output {
        let arguments = json!({"skill_name": skill});
        self.call("load_skill", arguments, ToolContext::default())
            .await
    }

    pub async fn read(&self, skill: &str, resource: &str) -> Output {
        self.read_as(skill, resource, json!({})).await
    }

    /// Reads a resource in a run with these values of the program.
    pub async fn read_as(&self, skill: &str, resource: &str, values: Value) -> Output {
        let arguments = json!({"skill_name": skill, "resource_name": resource});
        self.call("read_skill_resource", arguments, host(values))
            .await
    }

    pub async fn run(&self, skill: &str, script: &str, args: Value) -> Output {
        self.run_as(skill, script, args, json!({})).await
    }

    /// Runs a script in a run with these values of the program.
    pub async fn run_as(&self, skill: &str, script: &str, args: Value, values: Value) -> Output {
        let arguments = json!({"skill_name": skill, "script_name": script, "args": args});
        self.call("run_skill_script", arguments, host(values)).await
    }
}
