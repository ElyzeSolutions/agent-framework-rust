//! The tools of the items of an evaluation.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, FunctionCall, Message, Result,
};
use agent_framework_core::{
    Agent, AgentExt as _, AgentInfo, AgentStream, BoxFuture, ContextProvider, ExposedTools,
    RecordTools, ResponseStream, RunRequest, Session, Tool, Turn,
};
use agent_framework_evaluation::{AgentEvaluation, Check, EvalCase, EvalItem};
use agent_framework_harness::{HarnessBuilder, ToolApproval};
use agent_framework_skills::{
    InlineSkill, SkillFrontmatter, SkillsProvider, approve_all_skill_tools,
};
use agent_framework_testkit::{FakeClient, answer, in_time, say};
use futures_util::StreamExt as _;
use serde_json::json;

/// Runs with one tool, and says so in its answer.
struct Worker(AgentInfo, Tool);

impl Agent for Worker {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        assert!(
            request.options.tools.is_empty(),
            "the tools are only for the evaluation"
        );
        let mut answer = AgentResponse::new(vec![Message::assistant("Done")]);
        let mut exposed = ExposedTools::default();
        exposed.record(std::slice::from_ref(&self.1));
        exposed.write_to(&mut answer.additional_properties);
        ResponseStream::generate(async move |_| Ok(answer))
    }
}

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object", "properties": {}}))
}

fn has_only(tool: &Tool) -> Check {
    let tool = tool.clone();
    Check::new("has_explicit_tools", move |item| {
        item.tools.len() == 1 && item.tools.iter().all(|other| other.is_same(&tool))
    })
}

#[tokio::test]
async fn test_explicit_tools_override_fresh_run() {
    let agent = Worker(AgentInfo::default(), tool("configured"));
    let explicit = tool("explicit");
    let evaluation = AgentEvaluation::new(["Test"]).agent(&agent);
    let evaluation = evaluation.tools(&explicit).check(has_only(&explicit));
    assert_eq!(evaluation.run().await.unwrap()[0].passed(), 1);
}

#[tokio::test]
async fn test_explicit_tools_for_restored_response() {
    let answer = AgentResponse::new(vec![Message::assistant("Done")]);
    let saved = serde_json::to_string(&answer).unwrap();
    let case = EvalCase::new("Test").answered(serde_json::from_str(&saved).unwrap());
    let explicit = tool("load_skill");
    let evaluation = AgentEvaluation::new([case]).tools(&explicit);
    let results = evaluation.check(has_only(&explicit)).run().await.unwrap();
    assert_eq!(results[0].passed(), 1);
}

/// Brings other tools in each run, and counts the runs.
struct Changing(Arc<AtomicUsize>);

impl ContextProvider for Changing {
    fn id(&self) -> &'static str {
        "changing"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let run = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        let schema = json!({"type": "object", "properties": {}});
        turn.add_tool(tool(&format!("iteration_{run}")));
        let versioned = Tool::declaration("versioned", format!("Version {run}"), schema);
        turn.add_tool(versioned);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// After a call that a rule allows, the agent runs again, and its providers too. The answer knows the tools of both runs.
#[tokio::test]
async fn test_harness_stream_preserves_provider_tools() {
    for (is_approved, count) in [(true, 2), (false, 1)] {
        let load = FunctionCall::new("call_1", "load_skill", r#"{"skill_name": "test-skill"}"#);
        let client = FakeClient::new([answer(vec![Content::from(load)]), say("Done")]);
        let facts = SkillFrontmatter::new("test-skill", "A test skill.").unwrap();
        let skills = SkillsProvider::new([InlineSkill::new(facts, "Skill instructions.")]);
        let runs = Arc::new(AtomicUsize::new(0));
        let changing = Changing(Arc::clone(&runs));
        let approvals = ToolApproval::new();
        let approvals = if is_approved {
            approvals.approve_if(approve_all_skill_tools)
        } else {
            approvals
        };
        let harness = HarnessBuilder::new(client)
            .agent(|agent| agent.provider(skills).provider(changing))
            .without_compaction()
            .without_todo()
            .without_modes()
            .without_file_memory()
            .without_web_search()
            .approvals(approvals);
        let agent = harness.build().unwrap();
        let session = Session::new();
        let run = agent.run("Use the skill").session(&session);
        let mut stream = run.value(RecordTools).stream();
        let mut updates = Vec::new();
        while let Some(update) = in_time(stream.next()).await {
            let saved = serde_json::to_string(&update.unwrap()).unwrap();
            updates.push(serde_json::from_str::<AgentResponseUpdate>(&saved).unwrap());
        }
        let whole = in_time(stream.finish()).await.unwrap();
        let saved = serde_json::to_string(&whole).unwrap();
        let joined = AgentResponse::from_updates(updates).unwrap();
        for result in [whole, joined, serde_json::from_str(&saved).unwrap()] {
            let item = EvalItem::from_answer("Use the skill", &result);
            let item = item.with_tools_of(&result, None).unwrap();
            let tools = item.tools.iter().map(|tool| (tool.name(), tool));
            let tools: BTreeMap<_, _> = tools.collect();
            let mut expected = vec!["load_skill", "read_skill_resource", "run_skill_script"];
            expected.extend(["iteration_1", "iteration_2"].iter().take(count));
            expected.push("versioned");
            expected.sort_unstable();
            assert_eq!(tools.keys().copied().collect::<Vec<_>>(), expected);
            let version = format!("Version {count}");
            assert_eq!(tools["versioned"].spec().description, version);
        }
        assert_eq!(runs.load(Ordering::SeqCst), count);
    }
}
