//! The tools in the answer of a real agent.

mod loops;
mod test_evaluate_agent_tools;
mod test_to_eval_item;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ErrorKind, FunctionCall, JsonMap, Result,
    TOOL_DEFINITIONS,
};
use agent_framework_core::{
    AgentExt as _, BoxFuture, ContextProvider, RecordTools, Run, Tool, ToolContext, ToolRunner,
    Turn,
};
use agent_framework_evaluation::EvalItem;
use agent_framework_skills::{InlineSkill, SkillFrontmatter, SkillsProvider};
use agent_framework_testkit::{in_time, results};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

/// What one run gives to its reader.
struct Answered {
    /// All ways to the answer: as it is, saved and loaded, and joined from the updates.
    all: Vec<AgentResponse>,
    /// The updates of a stream, after they were saved and loaded.
    updates: Vec<AgentResponseUpdate>,
}

fn saved<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
    serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
}

async fn run(agent: &ChatAgent, text: &str, is_streamed: bool) -> Answered {
    read(agent.run(text), is_streamed).await
}

async fn read(run: Run<'_, ChatAgent>, is_streamed: bool) -> Answered {
    let run = run.value(RecordTools);
    if !is_streamed {
        let answer = in_time(run).await.unwrap();
        let all = vec![saved(&answer), answer];
        return Answered {
            all,
            updates: Vec::new(),
        };
    }
    let mut stream = run.stream();
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(saved(&update.unwrap()));
    }
    let answer = in_time(stream.finish()).await.unwrap();
    let joined = AgentResponse::from_updates(updates.clone()).unwrap();
    let all = vec![saved(&answer), answer, joined];
    Answered { all, updates }
}

/// The item of an answer. The tools come from the answer, so nobody has to know the agent.
fn item(answer: &AgentResponse) -> Result<EvalItem> {
    EvalItem::from_answer("Test", answer).with_tools_of(answer, None)
}

fn names(tools: &[Tool]) -> Vec<&str> {
    let mut names: Vec<&str> = tools.iter().map(Tool::name).collect();
    names.sort_unstable();
    names
}

/// The only tool with this name.
fn named<'a>(item: &'a EvalItem, name: &str) -> &'a Tool {
    let mut tools = item.tools.iter().filter(|tool| tool.name() == name);
    let tool = tools.next().unwrap();
    assert!(tools.next().is_none());
    tool
}

fn has_result(answer: &AgentResponse, text: &str) -> bool {
    results(&answer.messages)
        .iter()
        .any(|(_, result)| result.contains(text))
}

fn assert_changed(answer: &AgentResponse, name: &str) {
    let error = item(answer).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = format!("Tool '{name}' changed input schema");
    assert!(error.to_string().contains(&text), "{error}");
}

fn call(call_id: &str, name: &str, arguments: &Value) -> Content {
    FunctionCall::new(call_id, name, arguments.to_string()).into()
}

fn no_arguments() -> Value {
    json!({"type": "object", "properties": {}})
}

fn city() -> Value {
    json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]})
}

fn is_declaration(tool: &Tool) -> bool {
    matches!(tool.runner(), ToolRunner::Host)
}

/// A tool that answers with a text.
fn says(name: &str, description: &str, schema: Value, text: &'static str) -> Tool {
    Tool::with_schema(name, description, schema, move |_: JsonMap, _| {
        std::future::ready(text)
    })
}

/// A tool that takes these tools out of the run, and adds this one.
fn changes(
    name: &str,
    description: &str,
    schema: Value,
    out: &'static [&'static str],
    new: Option<Tool>,
) -> Tool {
    let change = move |_: JsonMap, context: ToolContext| {
        context.tools.remove(out);
        let added = context.tools.add(new.as_slice());
        std::future::ready(added.map(|()| "Changed"))
    };
    Tool::with_schema(name, description, schema, change)
}

const SKILL_TOOLS: [&str; 3] = ["load_skill", "read_skill_resource", "run_skill_script"];
const SKILL: &str = "Skill instructions.";

/// Gives an agent one skill, and counts the runs.
struct Skills(SkillsProvider, Arc<AtomicUsize>);

impl Skills {
    fn new() -> (Self, Arc<AtomicUsize>) {
        let about = SkillFrontmatter::new("test-skill", "A test skill.").unwrap();
        let provider = SkillsProvider::new([InlineSkill::new(about, SKILL)]);
        let runs = Arc::default();
        (
            Self(provider.load_without_approval(), Arc::clone(&runs)),
            runs,
        )
    }
}

impl ContextProvider for Skills {
    fn id(&self) -> &str {
        self.0.id()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.before_run(turn)
    }
}
