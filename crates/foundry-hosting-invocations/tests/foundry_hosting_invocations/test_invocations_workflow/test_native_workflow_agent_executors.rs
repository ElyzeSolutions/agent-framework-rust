//! Agents in a workflow, and models that still work.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponseUpdate, Content, ContinuationToken, JsonMap,
    Message, OperationState, Role,
};
use agent_framework_core::{ChatOptions, ClientInfo, Tool, ToolContext};
use agent_framework_foundry_hosting::{RequestContext, WorkflowTurn};
use agent_framework_testkit::{FakeClient, Reply, say};
use agent_framework_workflows::{
    AgentExecutor, Context, DataValue, Executor, RunValues, SubWorkflow, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use super::{call, giving, text, with_agent};
use crate::support::flows::{flow, host, text_turn};
use crate::support::states::States;
use crate::support::{Caller, hosted};

fn token() -> Option<ContinuationToken> {
    let token = ("resume".to_owned(), json!("token"));
    Some(ContinuationToken(JsonMap::from_iter([token])))
}

/// The model says something, and goes on.
fn progress(response: Option<&str>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        response_id: response.map(str::to_owned),
        continuation_token: token(),
        operation_state: Some(OperationState::InProgress),
        ..AgentResponseUpdate::text_part("working")
    }
}

fn terminal(response: Option<&str>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        response_id: response.map(str::to_owned),
        operation_state: Some(OperationState::Terminal),
        ..AgentResponseUpdate::default()
    }
}

fn finished(response: Option<&str>) -> AgentResponse {
    AgentResponse {
        response_id: response.map(str::to_owned),
        ..AgentResponse::new(vec![Message::assistant("finished")])
    }
}

#[tokio::test]
async fn test_nested_child_continuation_is_not_cleared_by_sibling_response() {
    for (first_id, second_id) in [
        (None, None),
        (Some("child-a-response"), Some("child-b-response")),
    ] {
        let make = move || {
            let go_on = move |text: String, ctx: Context<String, AgentResponseUpdate>| async move {
                ctx.output(progress(first_id));
                ctx.send(text);
                Ok(())
            };
            let finish = move |_: String, ctx: Context<(), AgentResponse>| async move {
                ctx.output(finished(second_id));
                Ok(())
            };
            let first = Executor::function("child-a", go_on).unwrap();
            let second = Executor::function("child-b", finish).unwrap();
            let child = WorkflowBuilder::new(&first).name("nested-continuation");
            let child = child.edge(&first, &second).output_from([&first, &second]);
            let child = SubWorkflow::new("nested", &child.build().unwrap()).direct_output();
            flow("nested-continuation-host", &child.build().unwrap())
        };
        let caller = Caller::local(host(&States::default(), make, text_turn));
        let reply = call(&caller, "nested").send(&text(false)).await;
        reply.assert_only(500, "workflow_invocation_failed");
    }
}

fn agent_flow(client: &FakeClient) -> Workflow {
    let agent = ChatAgent::builder(client.clone()).name("agent");
    let agent = AgentExecutor::new(Arc::new(agent.build().unwrap())).id("responder");
    flow("agent", &agent.build().unwrap())
}

/// The update of a model that works in the foreground.
fn of_model(contents: Vec<Content>) -> ChatResponseUpdate {
    ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        continuation_token: token(),
        operation_state: Some(OperationState::InProgress),
        ..ChatResponseUpdate::new(contents)
    }
}

fn end_of_model() -> ChatResponseUpdate {
    ChatResponseUpdate {
        operation_state: Some(OperationState::Terminal),
        ..ChatResponseUpdate::default()
    }
}

#[tokio::test]
async fn test_terminal_computer_use_pause_clears_foreground_continuation() {
    let click = vec![json!({"type": "click", "x": 1, "y": 2})];
    let click = Content::computer_call("computer-item", "computer-call", click).unwrap();
    let updates = vec![of_model(vec![click]), end_of_model()];
    let client = FakeClient::new([Reply::Updates(updates)]);
    let host = with_agent(&States::default(), move || agent_flow(&client));
    let reply = Caller::local(host).send(&text(false)).await;
    let frames = reply.frames();
    assert_eq!(reply.questions().len(), frames.len(), "{reply:?}");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["data"]["call_id"], "computer-call");
}

#[tokio::test]
async fn test_idless_terminal_clears_active_foreground_continuation() {
    let active = Some("active-response");
    for values in [
        vec![
            DataValue::new(progress(active)),
            DataValue::new(terminal(None)),
        ],
        vec![
            DataValue::new(progress(active)),
            DataValue::new(finished(None)),
        ],
        vec![
            DataValue::new(progress(None)),
            DataValue::new(terminal(active)),
        ],
        vec![
            DataValue::new(progress(active)),
            DataValue::new(terminal(active)),
            DataValue::new(progress(None)),
            DataValue::new(terminal(None)),
        ],
    ] {
        let reply = Caller::local(giving(values)).send(&text(false)).await;
        assert!(json!(reply.outputs()).to_string().contains("working"));
        assert!(!reply.body.contains("resume"));
    }
}

#[tokio::test]
async fn test_token_free_full_response_clears_in_progress_continuation() {
    let values = vec![
        DataValue::new(progress(None)),
        DataValue::new(finished(None)),
    ];
    let reply = Caller::local(giving(values)).send(&text(false)).await;
    let outputs = reply.outputs();
    assert_eq!(outputs.len(), 2);
    assert!(outputs[1].to_string().contains("finished"));
}

/// Two persons must agree, and then the model works.
fn reviewed(client: &FakeClient) -> Workflow {
    let ask = Executor::builder("review").on(|text: String, ctx: Context<String>| async move {
        ctx.ask_with_id::<_, String>("approve", text.clone());
        ctx.ask_with_id::<_, String>("confirm", text);
        Ok(())
    });
    let decide = |_: String, reply: String, ctx: Context<String>| async move {
        if ctx.request_id() == Some("confirm") {
            ctx.send(reply);
        }
        Ok(())
    };
    let review = ask.on_answer(decide).build().unwrap();
    let agent = ChatAgent::builder(client.clone()).name("agent");
    let agent = AgentExecutor::new(Arc::new(agent.build().unwrap())).id("model");
    let agent = agent.build().unwrap();
    let build = WorkflowBuilder::new(&review).name("foreground-hitl");
    build.edge(&review, &agent).build().unwrap()
}

#[tokio::test]
async fn test_hitl_foreground_provider_progress_completes_and_persists() {
    for is_stream in [false, true] {
        for restarts in [false, true] {
            let states = States::default();
            let updates = vec![of_model(vec![Content::text("APPROVED")]), end_of_model()];
            let client = FakeClient::new([Reply::Updates(updates)]);
            let container = || {
                let client = client.clone();
                Caller::local(host(&states, move || reviewed(&client), text_turn))
            };
            let mut caller = container();
            let asked = call(&caller, "pause").send(&text(false)).await;
            assert_eq!(asked.questions().len(), 2);
            assert_eq!(client.calls(), 0);
            if restarts {
                caller = container();
            }
            let replies = json!({"approve": "approved", "confirm": "confirmed"});
            let replies = json!({"responses": replies, "stream": is_stream});
            let reply = call(&caller, "complete").send(&replies).await;
            assert_eq!(reply.questions().len(), 0);
            assert!(json!(reply.outputs()).to_string().contains("APPROVED"));
            assert!(!reply.body.contains("continuation_token"));
            assert!(!reply.body.contains("resume"));
            assert_eq!(client.calls(), 1);
            let again = call(&container(), "complete").send(&replies).await;
            assert_eq!(again.body, reply.body);
            let stale = call(&caller, "stale").send(&replies).await;
            stale.assert_only(409, "invalid_workflow_turn");
            assert_eq!(client.calls(), 1);
        }
    }
}

#[tokio::test]
async fn test_unfinished_provider_tokens_are_not_published_or_committed() {
    for is_stream in [false, true] {
        for shows_progress in [false, true] {
            let mut first = of_model(vec![Content::text("unfinished")]);
            let mut updates = Vec::new();
            if shows_progress {
                updates.push(ChatResponseUpdate {
                    continuation_token: None,
                    ..of_model(Vec::new())
                });
            } else {
                first.operation_state = None;
            }
            updates.insert(0, first);
            let client = FakeClient::new([Reply::Updates(updates)]);
            let states = States::default();
            let caller = Caller::local(with_agent(&states, move || agent_flow(&client)));
            let reply = call(&caller, "unfinished").send(&text(is_stream)).await;
            assert_eq!(reply.status, if is_stream { 200 } else { 500 });
            assert_eq!(reply.failure().1, "workflow_invocation_failed");
            assert!(!reply.body.contains("event: done"));
            if !shows_progress {
                reply.assert_only(500, "workflow_invocation_failed");
            }
            assert!(!reply.body.contains("continuation_token"));
            let status = states.status("unfinished").await;
            assert_eq!(status.as_deref(), Some("blocked"));
        }
    }
}

type Seen = Arc<Mutex<Vec<(String, Option<Value>)>>>;

/// Notes the call and the tenant. Nothing about the user is in the JSON values, because a program can pass them on.
fn inspect(seen: &Seen) -> Tool {
    let seen = Arc::clone(seen);
    let run = move |_: JsonMap, ctx: ToolContext| {
        for name in ["session_id", "user_id", "call_id"] {
            assert_eq!(ctx.values.json(name), None);
        }
        let context = ctx.values.get::<RequestContext>().unwrap();
        let id = context.call_id.as_ref().unwrap().as_str().to_owned();
        let tenant = ctx.values.json("tenant_id").cloned();
        seen.lock().unwrap().push((id, tenant));
        async { "checked" }
    };
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema("inspect_runtime", "Looks at the values.", schema, run)
}

#[tokio::test]
async fn test_real_agent_client_options_tool_context_and_owned_resources_refresh_each_turn() {
    for is_stream in [false, true] {
        let seen = Seen::default();
        let states = States::default();
        let info = ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        };
        let look = |id: &str| {
            let contents = vec![Content::function_call(id, "inspect_runtime", "{}")];
            agent_framework_testkit::answer(contents)
        };
        let client = FakeClient::new([look("c1"), say("checked"), look("c2"), say("checked")]);
        let client = client.with_info(info);
        for number in 1..=2 {
            let (own, tool) = (client.clone(), inspect(&seen));
            let make = move || {
                let options = ChatOptions {
                    store: Some(true),
                    temperature: Some(0.2),
                    ..ChatOptions::default()
                };
                let agent = ChatAgent::builder(own.clone()).name("responder");
                let agent = agent.tools(vec![tool.clone()]).options(&options);
                let agent = AgentExecutor::new(Arc::new(agent.build().unwrap()));
                flow("real-agent", &agent.id("responder").build().unwrap())
            };
            let host = host(&states, make, |body| {
                let options = ChatOptions {
                    temperature: Some(0.7),
                    ..ChatOptions::default()
                };
                let values = RunValues::new().with("tenant_id", "trusted-tenant");
                let turn = WorkflowTurn::input(vec![Message::user("inspect")]);
                let turn = turn.with_options(options).with_values(values);
                Ok(turn.with_stream(body["stream"] == true))
            });
            let caller = Caller::new(host, hosted("")).with_session("session");
            let caller = caller.as_user("trusted-user", &format!("trusted-{number}"));
            let outputs = caller.send(&text(is_stream)).await.outputs();
            assert!(json!(outputs).to_string().contains("checked"));
        }
        let tenant = Some(json!("trusted-tenant"));
        let expected = [
            ("trusted-1".to_owned(), tenant.clone()),
            ("trusted-2".to_owned(), tenant),
        ];
        assert_eq!(*seen.lock().unwrap(), expected);
        let requests = client.requests();
        assert_eq!(requests.len(), 4);
        for request in requests {
            assert_eq!(request.options.temperature, Some(0.7));
            assert_eq!(request.options.store, Some(false));
            assert_eq!(request.options.extra.len(), 0);
        }
    }
}
