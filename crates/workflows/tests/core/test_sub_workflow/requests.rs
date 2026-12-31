use std::sync::{Arc, Mutex};

use agent_framework_core::Tool;
use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder};

#[tokio::test]
async fn test_propagated_sub_workflow_response_receives_runtime_tools() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let tools = Arc::clone(&seen);
    let asks = |_: String, ctx: Context| async move {
        ctx.ask_with_id::<String, String>("child-request", "Continue?".to_owned());
        Ok(())
    };
    let resume = move |_: String, _: String, ctx: Context| {
        let names: Vec<String> = ctx.tools().iter().map(|one| one.name().into()).collect();
        tools.lock().unwrap().push(names);
        async { Ok(()) }
    };
    let asker = Executor::builder("child-requester")
        .on(asks)
        .on_answer(resume);
    let child = WorkflowBuilder::new(asker.build().unwrap())
        .build()
        .unwrap();
    let child = SubWorkflow::new("child", &child)
        .propagate_requests()
        .build();
    let parent = WorkflowBuilder::new(child.unwrap()).build().unwrap();

    let result = parent.run("start".to_owned()).await.unwrap();
    let ids: Vec<&str> = result
        .requests()
        .iter()
        .map(|one| one.request_id.as_str())
        .collect();
    assert_eq!(ids, ["child-request"]);
    let run = parent
        .resume()
        .answer("child-request", "yes".to_owned())
        .tools([tool()]);
    run.await.unwrap();
    assert_eq!(*seen.lock().unwrap(), [["runtime_tool"]]);
}

fn tool() -> Tool {
    let schema = serde_json::json!({"type": "object"});
    Tool::declaration("runtime_tool", "A tool for one run.", schema)
}
