//! A message goes over several agents and executors, and stays as it is.

use std::collections::HashSet;

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, Context, Executor, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{Bench, agent, answer_of, model, seen, wire_ids};

const SHAPES: [&str; 8] = [
    "result",
    "error",
    "approval",
    "items",
    "inputs",
    "code-outputs",
    "shell-outputs",
    "image-outputs",
];

/// A message with a content whose field is absent, null or a value.
fn payload(shape: &str, presence: &str, has_extras: bool) -> Value {
    let mut leaf = json!({
        "type": "function_result",
        "call_id": "call",
        "additional_properties": {"metadata": {"flag": false, "count": 0}},
    });
    let field = match shape {
        "error" => {
            leaf =
                json!({"type": "error", "message": "tool diagnostic", "error_code": "tool_error"});
            "error_details"
        }
        "approval" => {
            leaf = json!({"type": "function_call", "call_id": "call", "name": "lookup"});
            "arguments"
        }
        _ => "result",
    };
    match presence {
        "absent" => {}
        "null" => leaf[field] = Value::Null,
        // The type of this field is a text.
        _ if shape == "error" => leaf[field] = json!("details"),
        _ => {
            let opaque = json!({"type": "function_result", "result": null});
            leaf[field] = json!({"flag": false, "opaque": opaque});
        }
    }
    if has_extras {
        leaf["future_content"] = json!({"type": "unregistered.payload", "value": null});
    }
    let outer = |kind: &str, edge: &str| json!({"type": kind, "call_id": "outer", edge: [&leaf]});
    let content = match shape {
        "approval" => {
            json!({"type": "function_approval_request", "id": "approval", "function_call": leaf})
        }
        "items" => outer("function_result", "items"),
        "inputs" => outer("code_interpreter_tool_call", "inputs"),
        "code-outputs" => outer("code_interpreter_tool_result", "outputs"),
        "shell-outputs" => outer("shell_tool_result", "outputs"),
        "image-outputs" => outer("image_generation_tool_result", "outputs"),
        _ => leaf,
    };
    json!({
        "type": "message",
        "role": "tool",
        "contents": [content],
        "message_id": "source",
        "author_name": "producer",
        "additional_properties": {"source_metadata": {"flag": false, "count": 0}},
    })
}

fn node(id: &str, client: &FakeClient, is_copied: bool) -> Executor {
    let mut executor = AgentExecutor::new(agent(id, client)).id(id);
    if is_copied {
        executor = executor.filter(|messages| messages);
    }
    executor.build().unwrap()
}

/// The message goes to `a`, over a relay to `b`, back to `a`, and then out.
fn graph(message: &Message, clients: &[FakeClient; 2], is_copied: bool) -> Workflow {
    let message = message.clone();
    let seed = Executor::function(
        "seed",
        move |_: String, ctx: Context<AgentExecutorResponse>| {
            let answer = AgentResponse::new(vec![message.clone()]);
            ctx.send(answer_of("seed", answer, vec![message.clone()]));
            async { Ok(()) }
        },
    );
    let relay = |prior: AgentExecutorResponse,
                 ctx: Context<AgentExecutorResponse, Vec<Message>>| {
        if prior.full_conversation.len() == 4 {
            ctx.output(prior.full_conversation);
        } else {
            ctx.send(prior);
        }
        async { Ok(()) }
    };
    let back = |prior: AgentExecutorResponse, ctx: Context<AgentExecutorResponse>| {
        ctx.send(prior);
        async { Ok(()) }
    };
    let (seed, relay) = (seed.unwrap(), Executor::function("relay", relay).unwrap());
    let back = Executor::function("return", back).unwrap();
    let (a, b) = (
        node("a", &clients[0], is_copied),
        node("b", &clients[1], is_copied),
    );
    let build = WorkflowBuilder::new(&seed)
        .name("context-presence")
        .output_from([&relay]);
    let build = build.chain([&seed, &a, &relay, &b, &back]).edge(&back, &a);
    build.build().unwrap()
}

/// Runs the graph and checks what each agent got.
async fn check(shape: &str, payload: &Value) {
    let message: Message = serde_json::from_value(payload.clone()).unwrap();
    let wire = serde_json::to_value(&message).unwrap();
    for is_copied in [false, true] {
        let clients = [model(&["reply-a", "reply-a2"]), model(&["reply-b"])];
        let (kept, source) = (clients.clone(), message.clone());
        let mut bench = Bench::new(move || graph(&source, &kept, is_copied));
        let turn = bench.run("context-presence", "root", json!("go")).await;
        let output: Vec<Message> = turn.outputs()[0].get().unwrap();
        assert_eq!(serde_json::to_value(&output[0]).unwrap(), wire);
        bench.same_after_restart("root", &turn).await;

        let [(_, first), (_, second), (_, third)] = &*bench.asked else {
            panic!("three requests: {:?}", bench.asked);
        };
        for request in [first, second] {
            assert_eq!(request["contextMessages"][0], wire);
            assert_eq!(wire_ids(request)[0], wire_ids(first)[0]);
        }
        // The first agent has the message and its own answer already.
        assert!(!wire_ids(third).contains(&wire_ids(first)[0]));
        assert_eq!(wire_ids(third).len(), 1);
        for request in [first, second, third] {
            let ids: HashSet<_> = wire_ids(request).into_iter().collect();
            assert_eq!(ids.len(), wire_ids(request).len());
        }
        assert_eq!((clients[0].calls(), clients[1].calls()), (2, 1));
        // The engine never sends an open question for a permission to a model, and no result of a history without its call.
        let is_new = |number: usize| match shape {
            "approval" => false,
            "result" | "items" => number == 0,
            _ => true,
        };
        for client in &clients {
            for (number, call) in seen(client).iter().enumerate() {
                let sources = call.iter().filter(|text| text.starts_with("tool:"));
                let expected = usize::from(is_new(number));
                assert_eq!(sources.count(), expected, "{payload} {call:?}");
            }
        }
    }
}

#[tokio::test]
async fn test_registered_multihop_context_presence_matches_full_projection() {
    for shape in SHAPES {
        for presence in ["absent", "null", "value"] {
            check(shape, &payload(shape, presence, false)).await;
        }
    }
}

#[tokio::test]
async fn test_registered_context_keeps_inert_extras_without_exposing_raw_sdk_objects() {
    for shape in ["result", "approval", "shell-outputs"] {
        check(shape, &payload(shape, "null", true)).await;
    }
}
