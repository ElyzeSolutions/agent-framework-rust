//! A workflow as an agent, behind the adapter for agents.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_ag_ui::AgUiAgent;
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_orchestrations::SequentialBuilder;
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{ExecutorBuilder, WorkflowAgentBuilder};

use crate::support::workflow::{Open, alone, approval, starts, texts};
use crate::support::*;

/// Asks for a refund, and gives the answer of the person to `show`.
fn asks(
    arguments: &Value,
    show: impl Fn(&Content) -> String + Send + Sync + 'static,
) -> ExecutorBuilder {
    let question = approval("approval-1", "submit_refund", "refund-call", arguments);
    let show = Arc::new(show);
    starts("approval", move |ctx| {
        ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        async { Ok(()) }
    })
    .on_answer(move |_: Content, answer: Content, ctx: Open| {
        ctx.output(show(&answer));
        async { Ok(()) }
    })
}

/// `{response.type}:{response.approved}`
fn verdict(answer: &Content) -> String {
    let kind = text(&as_json(answer)["type"]);
    let is_yes = answer.as_approval_response().expect("a decision").approved;
    format!("{kind}:{is_yes}")
}

fn screen_of(workflow: WorkflowAgentBuilder, thread: &'static str) -> Talk {
    Talk::new(AgUiAgent::new(workflow.build().unwrap()), thread)
}

/// The client says that it has a tool with the name of the call. The workflow does not take it.
fn with_tool(fields: Value) -> Value {
    let schema = json!({
        "type": "object",
        "properties": {"order_id": {"type": "string"}, "amount": {"type": "number"}},
    });
    let tool = json!({
        "name": "submit_refund",
        "description": "Submit a refund",
        "parameters": schema,
    });
    joined(&[fields, json!({"tools": [tool]})])
}

async fn say(talk: &Talk, text: &str) -> Value {
    let events = talk.send(&with_tool(user(text))).await;
    no_error(&events);
    events
}

async fn resume(talk: &Talk, answer: Value) -> Value {
    let input = json!({"messages": [], "resume": [answer]});
    talk.send(&with_tool(input)).await
}

#[tokio::test]
async fn test_endpoint_workflow_as_agent_resumes_with_client_tools() {
    let arguments = json!({"order_id": "12345", "amount": 89.99});
    let workflow = alone(asks(&arguments, |answer| {
        let answer = answer.as_approval_response().unwrap();
        dumps(&Value::Object(
            answer
                .function_call
                .as_deref()
                .unwrap()
                .as_function_call()
                .unwrap()
                .arguments_map(),
        ))
    }));
    let talk = screen_of(workflow.as_agent(), "thread-client-tools");
    let asked = interrupts_in(&say(&talk, "Refund the order").await);
    assert_eq!(asked[0]["id"], "refund-call");
    let payload = json!({"accepted": true, "amount": 49.5});
    let events = resume(&talk, answer("refund-call", &payload)).await;
    no_error(&events);
    let arguments: Value = serde_json::from_str(&texts(&events)).unwrap();
    assert_eq!(arguments, json!({"amount": 49.5, "order_id": "12345"}));
}

#[tokio::test]
async fn test_endpoint_workflow_as_agent_cancellation_allows_next_turn() {
    let runs = AtomicUsize::new(0);
    let arguments = json!({"order_id": "12345"});
    let question = approval("approval-1", "submit_refund", "refund-call", &arguments);
    let executor = starts("approval", move |ctx| {
        if runs.fetch_add(1, Ordering::SeqCst) == 0 {
            ctx.ask_with_id::<_, Content>("approval-1", question.clone());
        } else {
            ctx.output("Follow-up completed.".to_owned());
        }
        async { Ok(()) }
    });
    let executor = executor.on_answer(|_: Content, _: Content, ctx: Open| async move {
        ctx.output("Approval resolved.".to_owned());
        Ok(())
    });
    let talk = screen_of(alone(executor).as_agent(), "thread-cancel");
    say(&talk, "Refund the order").await;
    no_error(&resume(&talk, cancel("refund-call")).await);
    let events = say(&talk, "Continue without the refund").await;
    assert_eq!(texts(&events), "Follow-up completed.");
}

#[tokio::test]
async fn test_endpoint_workflow_as_agent_rejection_reaches_response_handler() {
    let workflow = alone(asks(&json!({"order_id": "12345"}), verdict));
    let talk = screen_of(workflow.as_agent(), "thread-reject");
    say(&talk, "Refund the order").await;
    let payload = json!({"accepted": false});
    let events = resume(&talk, answer("refund-call", &payload)).await;
    no_error(&events);
    assert_eq!(texts(&events), "function_approval_response:false");
}

/// `FailFirstResumeProvider`: fails in the second run.
#[derive(Default)]
struct FailsOnce(AtomicUsize);

impl ContextProvider for FailsOnce {
    fn id(&self) -> &'static str {
        "fail-first-resume"
    }

    fn before_run<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let run = self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if run == 1 {
                return Err(Error::new(ErrorKind::Other, "transient workflow failure"));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn test_endpoint_workflow_as_agent_rejection_retries_after_transient_failure() {
    let workflow = alone(asks(&json!({"order_id": "12345"}), verdict));
    let agent = workflow.as_agent().provider(FailsOnce::default());
    let talk = screen_of(agent, "thread-reject-retry");
    say(&talk, "Refund the order").await;
    let rejected = answer("refund-call", &json!({"accepted": false}));
    let events = resume(&talk, rejected.clone()).await;
    assert_eq!(len(&codes(&events)), 1);
    let events = resume(&talk, rejected).await;
    no_error(&events);
    assert_eq!(texts(&events), "function_approval_response:false");
}

#[tokio::test]
async fn test_endpoint_with_workflow_as_agent_stream_output() {
    let named = |name: &str, text: &str| {
        let client = FakeClient::new([says(text)]);
        let agent = ChatAgent::builder(client).name(name).build();
        Arc::new(agent.expect("an agent"))
    };
    let agents = [named("brainstorm", "Idea"), named("reviewer", "Review")];
    let workflow = SequentialBuilder::new(agents).build().unwrap();
    let agent = AgUiAgent::new(workflow.as_agent().build().unwrap());
    let events = Talk::new(agent, "thread-sequence").say("Hello").await;
    in_order(
        &events,
        &["RUN_STARTED", "TEXT_MESSAGE_CONTENT", "RUN_FINISHED"],
    );
}
