//! Spans of workflows in cases that Microsoft does not test.

use std::time::Duration;

use agent_framework_core::AgentExt as _;
use agent_framework_core::telemetry::{FreshProcess, Telemetry, features};
use agent_framework_telemetry::TelemetryConversation;
use agent_framework_testkit::Recorder;
use agent_framework_workflows::{
    Context, Executor, FunctionWorkflow, RunContext, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowEvent, WorkflowMessage,
};
use futures_util::StreamExt as _;
use serde_json::json;

fn telemetry(recorder: &Recorder, sensitive: &str) -> Telemetry {
    let variables = [("ENABLE_SENSITIVE_DATA", sensitive)];
    recorder.telemetry(&variables).unwrap()
}

fn show(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<(), String>| async move {
        tokio::task::yield_now().await;
        ctx.output(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// A task of its own has no active span.
#[tokio::test]
async fn a_message_of_a_task_belongs_to_its_executor() {
    let recorder = Recorder::start();
    let handler = |text: String, ctx: Context<String>| async move {
        tokio::spawn(async move { ctx.send(text) }).await?;
        Ok(())
    };
    let executor = Executor::function("one", handler).unwrap();
    let build = WorkflowBuilder::new(&executor).telemetry(telemetry(&recorder, "false"));
    build.build().unwrap().run("text".to_owned()).await.unwrap();
    let send = recorder.span("message.send");
    assert!(send.is_in(&recorder.span("executor.process one")));
}

#[tokio::test]
async fn a_task_that_stays_behind_does_not_keep_the_spans_open() {
    let recorder = Recorder::start();
    let handler = |_: String, ctx: Context<String>| async move {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(600)).await;
            ctx.send("too late".to_owned());
        });
        Ok(())
    };
    let executor = Executor::function("one", handler).unwrap();
    let build = WorkflowBuilder::new(&executor).telemetry(telemetry(&recorder, "false"));
    let workflow = build.build().unwrap();
    workflow.run("text".to_owned()).await.unwrap();
    assert!(recorder.spans().iter().all(|span| span.is_closed));
}

/// Only the outer workflow has the switches and the conversation.
#[tokio::test]
async fn a_sub_workflow_is_inside_of_its_executor() {
    let recorder = Recorder::start();
    let inner = WorkflowBuilder::new(show("deep")).name("inner");
    let inner = inner.build().unwrap();
    let step = SubWorkflow::new("step", &inner).direct_output();
    let outer = WorkflowBuilder::new(step.build().unwrap()).name("outer");
    let outer = outer.telemetry(telemetry(&recorder, "false"));
    let outer = outer.build().unwrap();
    let conversation = TelemetryConversation::new("ticket-7");
    let run = outer.run("text".to_owned()).value(conversation);
    run.await.unwrap();
    let step = recorder.span("executor.process step");
    assert!(step.is_in(&recorder.span("invoke_workflow outer")));
    let inner = recorder.span("invoke_workflow inner");
    assert!(inner.is_in(&step));
    let conversation = inner.get("gen_ai.conversation.id");
    assert_eq!(conversation.as_deref(), Some("ticket-7"));
    assert!(recorder.span("executor.process deep").is_in(&inner));
}

#[tokio::test]
async fn three_workflows_at_once_keep_their_spans_apart() {
    let recorder = Recorder::start();
    let build = |name: &str| -> Workflow {
        let build = WorkflowBuilder::new(show(name)).name(name);
        build
            .telemetry(telemetry(&recorder, "false"))
            .build()
            .unwrap()
    };
    let [one, two, three] = ["one", "two", "three"].map(build);
    let run = |workflow: &Workflow| workflow.run("text".to_owned()).into_future();
    let (a, b, c) = tokio::join!(run(&one), run(&two), run(&three));
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    for name in ["one", "two", "three"] {
        let run = recorder.span(&format!("invoke_workflow {name}"));
        assert!(run.is_first());
        let executor = recorder.span(&format!("executor.process {name}"));
        assert!(executor.is_in(&run));
    }
}

/// A checkpoint can come from another program. Its telemetry must never stop the restore.
#[test]
fn a_message_with_broken_trace_contexts_loads() {
    let message = WorkflowMessage::new(
        agent_framework_workflows::DataValue::new("text".to_owned()),
        "one",
    );
    let good = serde_json::to_value(&message).unwrap();
    assert_eq!(good.get("trace_contexts"), None);
    let garbage = [json!(null), json!(7), json!([{"other": 1}]), json!(["x"])];
    for garbage in garbage {
        let mut json = good.clone();
        json["trace_contexts"] = garbage;
        let message: WorkflowMessage = serde_json::from_value(json).unwrap();
        assert_eq!(message.trace_contexts, []);
    }
}

/// The program can decide about the events of a run without the telemetry.
#[tokio::test]
async fn the_switch_of_the_workflow_wins_for_its_events() {
    for (switch, own, wanted) in [
        ("true", None, true),
        ("true", Some(false), false),
        ("false", None, false),
        ("false", Some(true), true),
    ] {
        let recorder = Recorder::start();
        let fails = |_: String, _: Context| async { Err("my secret".into()) };
        let executor = Executor::function("fails", fails).unwrap();
        let mut build = WorkflowBuilder::new(executor).telemetry(telemetry(&recorder, switch));
        if let Some(own) = own {
            build = build.sensitive_data(own);
        }
        let mut stream = build.build().unwrap().run("text".to_owned()).stream();
        let mut texts = Vec::new();
        while let Some(Ok(event)) = stream.next().await {
            if let WorkflowEvent::Failed { details }
            | WorkflowEvent::ExecutorFailed { details, .. } = event
            {
                texts.push(details.message.contains("my secret"));
            }
        }
        assert_eq!(texts, [wanted; 2]);
        // The spans follow only the telemetry.
        let told = recorder.everything().contains("my secret");
        assert_eq!(told, switch == "true");
    }
}

#[tokio::test]
async fn a_function_reads_the_values_of_its_run() {
    let function = |_: String, run: RunContext| async move {
        let id = run.values().get::<TelemetryConversation>();
        Ok(id.map_or_else(String::new, |id| id.as_str().to_owned()))
    };
    let workflow = FunctionWorkflow::builder("reads", function).build();
    let conversation = TelemetryConversation::new("ticket-7");
    let run = workflow.run("text".to_owned()).value(conversation);
    assert_eq!(run.await.unwrap().outputs::<String>(), ["ticket-7"]);
}

/// A question is no failure: the run ends well, and its next run is a new span.
#[tokio::test]
async fn a_function_that_waits_for_an_answer_completes_its_span() {
    let recorder = Recorder::start();
    let function = |_: String, run: RunContext| async move {
        let answer: String = run.ask_with_id("asked", "really?".to_owned()).await?;
        Ok(answer)
    };
    let workflow = FunctionWorkflow::builder("asks", function);
    let workflow = workflow.telemetry(telemetry(&recorder, "false")).build();
    workflow.run("text".to_owned()).await.unwrap();
    let run = recorder.span("invoke_workflow asks");
    assert!(run.is_closed && !run.is_error());
    let run = workflow.resume().answer("asked", "yes".to_owned());
    run.await.unwrap();
    let lines = recorder.lines();
    let ends = lines
        .iter()
        .filter(|line| line.message == "workflow.completed");
    assert_eq!(ends.count(), 2);
}

#[tokio::test]
async fn a_workflow_as_an_agent_passes_its_values_to_the_run() {
    let recorder = Recorder::start();
    let handler = |_: Vec<agent_framework_core::types::Message>, _: Context| async { Ok(()) };
    let executor = Executor::function("reads", handler).unwrap();
    let workflow = WorkflowBuilder::new(executor).name("hosted");
    let workflow = workflow.telemetry(telemetry(&recorder, "false"));
    let agent = workflow.build().unwrap().as_agent().build().unwrap();
    let conversation = TelemetryConversation::new("ticket-7");
    agent.run("hello").value(conversation).await.unwrap();
    let run = recorder.span("invoke_workflow hosted");
    let conversation = run.get("gen_ai.conversation.id");
    assert_eq!(conversation.as_deref(), Some("ticket-7"));
}

/// A crate with ready workflows has a feature of its own.
#[test]
fn a_build_can_count_as_another_feature() {
    let process = FreshProcess::start();
    let ready = WorkflowBuilder::new(show("one")).feature(32);
    ready.build().unwrap();
    let token = |number: u8| Some(format!("v1.{:x}", 1_u128 << number));
    assert_eq!(process.token(), token(32));
    process.reset();
    WorkflowBuilder::new(show("one")).build().unwrap();
    assert_eq!(process.token(), token(features::WORKFLOW));
}
