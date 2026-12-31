//! .NET: `WorkflowSessionTests.cs`.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, FunctionResult, Message};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{Context, Executor, WorkflowBuilder};

#[tokio::test]
async fn typed_request_port_validates_tool_result_before_delivery_async() {
    for (result, expected) in [("3", Some(3)), ("null", None), ("wrong", None)] {
        let received = Arc::new(Mutex::new(Vec::new()));
        let build = Executor::builder("asks").on(|_: Vec<Message>, ctx: Context| async move {
            ctx.ask_with_id::<_, i64>("quantity", "How many?".to_owned());
            Ok(())
        });
        let seen = Arc::clone(&received);
        let build = build.on_answer(move |_: String, quantity: i64, _: Context| {
            seen.lock().unwrap().push(quantity);
            std::future::ready(Ok(()))
        });
        let start = build.build().unwrap();
        let workflow = WorkflowBuilder::new(&start).build().unwrap();
        let agent = workflow.as_agent().build().unwrap();
        let session = Session::new();
        let first = agent.run("Start").session(&session);
        let asked = in_time(first.into_future()).await.unwrap();
        assert_eq!(asked.messages.len(), 1);

        let result = FunctionResult::new("quantity", vec![Content::text(result)]);
        let reply = agent.run(Content::from(result)).session(&session);
        let answer = in_time(reply.into_future()).await;
        assert_eq!(answer.is_ok(), expected.is_some());
        if let Err(error) = answer {
            assert!(error.message().contains("integer"), "{error}");
        }
        assert_eq!(*received.lock().unwrap(), Vec::from_iter(expected));
    }
}
