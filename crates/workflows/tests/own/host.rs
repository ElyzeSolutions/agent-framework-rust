//! A host that runs the executors of a workflow itself.

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_workflows::{
    AgentExecutorResponse, AgentView, Context, DataValue, Delivery, DeliveryStatus, EdgeRunner,
    Executor, Memory, RunnerContext, SubWorkflow, WorkflowBuilder, WorkflowMessage,
};

fn upper(id: &str) -> Result<Executor> {
    Executor::function(id, |text: String, ctx: Context<String>| async move {
        ctx.send(text.to_uppercase());
        Ok(())
    })
}

fn join(id: &str) -> Result<Executor> {
    Executor::function(
        id,
        |texts: Vec<String>, ctx: Context<(), String>| async move {
            ctx.output(texts.join("+"));
            Ok(())
        },
    )
}

fn message(text: &str, source: &str) -> WorkflowMessage {
    WorkflowMessage::new(DataValue::new(text.to_owned()), source)
}

#[tokio::test]
async fn a_route_names_the_executors_and_runs_none() -> Result<()> {
    let (start, left, right) = (upper("start")?, upper("left")?, upper("right")?);
    let end = join("end")?;
    let workflow = WorkflowBuilder::new(&start)
        .fan_out(&start, [&left, &right])
        .fan_in([&left, &right], &end)
        .build()?;
    let groups = workflow.graph().groups().iter();
    let edges = groups.map(|group| EdgeRunner::new(group.clone(), workflow.graph()));
    let edges: Vec<EdgeRunner> = edges.collect::<Result<_>>()?;
    let of = |source: &str| {
        let mut found = edges.iter();
        let found = found.find(|edge| edge.group().source_ids().contains(&source));
        found.expect("a group of the source")
    };

    let route = of("start").route(message("a", "start")).await?;
    assert_eq!(route.status, DeliveryStatus::Delivered);
    let ids: Vec<&str> = route
        .runs
        .iter()
        .map(|(executor, _)| executor.id())
        .collect();
    assert_eq!(ids, ["left", "right"]);

    let first = of("left").route(message("second", "right")).await?;
    assert_eq!(first.status, DeliveryStatus::Buffered);
    let route = of("left").route(message("first", "left")).await?;
    let [(executor, delivery)] = &*route.runs else {
        panic!("one executor gets the list");
    };
    assert_eq!(executor.id(), "end");
    assert_eq!(delivery.sources, ["left", "right"]);

    // The delivery can go to another process, and run there.
    let saved = serde_json::to_string(delivery)?;
    let context = RunnerContext::new();
    executor
        .run(serde_json::from_str(&saved)?, &context)
        .await?;
    let outputs = context.take_events().into_iter();
    let outputs: Vec<String> = outputs
        .filter_map(|event| event.output::<String>())
        .collect();
    assert_eq!(outputs, ["first+second"]);
    Ok(())
}

#[test]
fn only_an_executor_with_a_memory_keeps_state() -> Result<()> {
    let memory = Memory::new(0_u32);
    let counts = Executor::builder("counts")
        .keep("count", &memory)
        .on(|_: String, _: Context| async move { Ok(()) })
        .build()?;
    assert!(counts.keeps_state());
    assert!(!upper("upper")?.keeps_state());
    Ok(())
}

#[test]
fn an_executor_tells_the_settings_of_its_inner_workflow() -> Result<()> {
    let start = upper("start")?;
    let inner = WorkflowBuilder::new(&start).name("inner").build()?;
    let step = SubWorkflow::new("step", &inner).direct_output().build()?;
    let settings = step.sub_workflow().expect("a workflow inside");
    assert_eq!(settings.workflow().name(), "inner");
    assert!(settings.has_direct_output());
    assert!(!settings.propagates_requests());
    assert!(start.sub_workflow().is_none());
    Ok(())
}

#[test]
fn a_view_reads_all_that_an_agent_takes() {
    let view = AgentView::default();
    let texts = |data: DataValue| {
        let request = view.request(&data)?;
        Some(
            request
                .messages
                .iter()
                .map(Message::text)
                .collect::<Vec<_>>(),
        )
    };
    let prior = AgentExecutorResponse {
        executor_id: "writer".to_owned(),
        agent_response: AgentResponse::new(vec![Message::assistant("b")]),
        full_conversation: vec![Message::user("a"), Message::assistant("b")],
    };
    let expected = Some(vec!["a".to_owned(), "b".to_owned()]);
    assert_eq!(texts(DataValue::new(prior)), expected);
    let list = vec!["a".to_owned(), "b".to_owned()];
    assert_eq!(texts(DataValue::new(list)), expected);
    let one = Some(vec!["a".to_owned()]);
    assert_eq!(texts(DataValue::new("a".to_owned())), one);
    assert_eq!(texts(DataValue::new(Message::user("a"))), one);
    assert_eq!(texts(DataValue::new(5_i64)), None);
}
