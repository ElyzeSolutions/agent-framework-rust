//! .NET: `RouteBuilderTests.cs`.

use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
use serde_json::{Value, json};

use super::helpers::done;

#[tokio::test]
async fn add_catch_all_void_overloads_route_unexpected_message_async() {
    let build = Executor::builder("executor").on(|text: String, ctx: Context<(), Value>| {
        ctx.output(json!({ "text": text }));
        std::future::ready(Ok(()))
    });
    let build = build.on(|other: Value, ctx: Context<(), Value>| async move {
        ctx.output(json!({ "other": other }));
        Ok(())
    });
    let workflow = WorkflowBuilder::new(build.build().unwrap())
        .build()
        .unwrap();
    let known = done(workflow.run("hello".to_owned())).await;
    assert_eq!(known.outputs::<Value>(), [json!({"text": "hello"})]);
    let payload = json!({"value": "hello"});
    let unknown = done(workflow.run(payload.clone())).await;
    assert_eq!(unknown.outputs::<Value>(), [json!({ "other": payload })]);
    let number = done(workflow.run(3)).await;
    assert_eq!(number.outputs::<Value>(), [json!({"other": 3})]);
}
