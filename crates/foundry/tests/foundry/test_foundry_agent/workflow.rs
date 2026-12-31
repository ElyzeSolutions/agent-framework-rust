//! Two agents one after the other, without a state at the service.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_core::{MiddlewareSet, Tool, ToolCall, ToolError, from_fn};
use agent_framework_foundry::FoundryAgent;
use agent_framework_testkit::tool;
use agent_framework_workflows::{AgentExecutor, Executor, WorkflowBuilder};
use serde_json::{Value, json};

use crate::agents::{Script, answered, builder};
use crate::requests::run;

/// A tool that answers with this text and its argument.
fn lookup(name: &str, found: &'static str) -> Tool {
    tool(name, &["query"], move |values| {
        format!("{found} {}", values["query"].as_str().unwrap())
    })
}

/// Blocks `guarded_lookup` and ends the run.
fn policy() -> MiddlewareSet {
    MiddlewareSet::new().with_tool(from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            if call.tool().name() != "guarded_lookup" {
                return next.run(call).await;
            }
            call.output = Some(vec![Content::text("Blocked by policy")]);
            Err(ToolError::EndRun(None))
        })
    }))
}

fn call(name: &str, id: &str, query: &str) -> Value {
    json!({
        "type": "function_call",
        "id": format!("fc_{id}"),
        "call_id": format!("call_{id}"),
        "name": name,
        "arguments": json!({"query": query}).to_string(),
        "status": "completed",
    })
}

fn node(agent: FoundryAgent, id: &str) -> Executor {
    AgentExecutor::new(Arc::new(agent)).id(id).build().unwrap()
}

/// The values of one field of these items.
fn field<'a>(items: &'a [Value], key: &str) -> Vec<&'a Value> {
    items.iter().map(|item| &item[key]).collect()
}

/// The service refuses a call without the reasoning that belongs to it, so the second agent gets the whole batch in its order.
#[test]
fn test_foundry_agent_workflow_replays_parallel_reasoning_function_group() {
    for is_blocked in [false, true] {
        let mut calls = answered("", json!({"id": "resp_research_tool"}));
        calls["output"] = json!([
            {
                "type": "reasoning",
                "id": "rs_required",
                "encrypted_content": "encrypted-reasoning",
                "summary": [{"type": "summary_text", "text": "I need both local tools."}],
            },
            call("lookup_docs", "paired", "Agent Framework"),
            call("guarded_lookup", "guarded", "stateless replay"),
        ]);
        let research = answered(
            "Microsoft Agent Framework",
            json!({"id": "resp_research_final"}),
        );
        let summary = "The research result was Microsoft Agent Framework.";
        let summary = answered(summary, json!({"id": "resp_summary"}));
        // The second request also comes after a blocked call: the conversation of the service needs the results.
        let script = Script::new([calls, research, summary]);
        let client = |name: &str| {
            let client = builder().project(script.project()).agent_name(name);
            client.build().unwrap()
        };
        let tools = [
            lookup("lookup_docs", "Found documentation for"),
            lookup("guarded_lookup", "Found guarded documentation for"),
        ];
        let research = client("research-agent").as_agent(|agent| {
            let agent = agent.tools(tools);
            if is_blocked {
                agent.middleware(policy())
            } else {
                agent
            }
        });
        let research = node(research.unwrap(), "research");
        let second = client("summary-agent").as_agent(|agent| agent).unwrap();
        let second = node(second, "summary");
        let workflow = WorkflowBuilder::new(&research)
            .output_from([&second])
            .edge(&research, &second);
        let workflow = workflow.build().unwrap();
        let question = "Research Agent Framework and summarize the result";
        let result = run(async { workflow.run(question.to_owned()).await }).unwrap();

        let outputs = result.outputs::<AgentResponse>();
        let last = outputs.last().unwrap().text();
        assert_eq!(last, "The research result was Microsoft Agent Framework.");
        let bodies = script.bodies();
        let names: Vec<_> = bodies
            .iter()
            .map(|body| &body["agent_reference"]["name"])
            .filter(|name| *name == "summary-agent")
            .collect();
        assert_eq!(names.len(), 1);
        let input = bodies.last().unwrap()["input"].as_array().unwrap();
        let mut kinds = vec![
            "message",
            "reasoning",
            "function_call",
            "function_call",
            "function_call_output",
            "function_call_output",
        ];
        if !is_blocked {
            kinds.push("message");
        }
        assert_eq!(field(input, "type"), kinds);
        assert_eq!(input[1]["encrypted_content"], "encrypted-reasoning");
        let ids = ["call_paired", "call_guarded"];
        assert_eq!(field(&input[2..4], "call_id"), ids);
        assert_eq!(field(&input[4..6], "call_id"), ids);
        let guarded = if is_blocked {
            "Blocked by policy"
        } else {
            "Found guarded documentation for stateless replay"
        };
        let expected = ["Found documentation for Agent Framework", guarded];
        assert_eq!(field(&input[4..6], "output"), expected);
    }
}
