//! An agent gets one message after the other.

use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder};
use serde_json::json;

use crate::bench::{Bench, Todo, different, model, node, seen, single, wire_ids};

#[tokio::test]
async fn test_registered_agent_queue_is_fifo_without_repeating_consumed_messages() {
    let texts = ["m0", "m1", "m2", "m3", "m4", "m5"];
    for has_child in [false, true] {
        let client = model(&["r0", "r1", "r2", "r3", "r4", "r5"]);
        let kept = client.clone();
        let mut bench = Bench::new(move || {
            let run = move |_: String, ctx: Context<String>| {
                for text in texts {
                    ctx.send_to("agent", text.to_owned());
                }
                if has_child {
                    ctx.send_to("sub", "hold".to_owned());
                }
                async { Ok(()) }
            };
            let seed = Executor::function("seed", run).unwrap();
            let agent = node("agent", &kept);
            let build = WorkflowBuilder::new(&seed)
                .name("agent-queue")
                .edge(&seed, &agent);
            let build = if has_child {
                let run = |_: String, _: Context| async {
                    unreachable!("the inner workflow waits while the agent works")
                };
                let inner = single("queue-child", &Executor::function("child", run).unwrap());
                build.edge(&seed, &SubWorkflow::new("sub", &inner).build().unwrap())
            } else {
                build
            };
            build.build().unwrap()
        });
        let turn = bench.start("agent-queue", "root", json!("go")).await;
        let mut turn = bench.step("root", turn.only()).await;
        let is_agent = |todo: &&Todo| matches!(todo, Todo::Agent { .. });
        for text in texts {
            let calls: Vec<Todo> = turn.todo.iter().filter(is_agent).cloned().collect();
            let [call @ Todo::Agent { entity, input, .. }] = &*calls else {
                panic!("one message at a time: {:?}", turn.todo);
            };
            assert_eq!(entity, "@dafx-agent-queue-agent@root");
            assert_eq!(input["message"], text);
            assert_eq!(wire_ids(input).len(), 1);
            turn = bench.step("root", call).await;
        }
        let ids = bench
            .asked
            .iter()
            .flat_map(|(_, request)| wire_ids(request));
        assert_eq!(different(ids), texts.len());
        let calls = seen(&client);
        let last = calls
            .iter()
            .map(|call| call.last().unwrap().trim_start_matches("user:"));
        assert_eq!(last.collect::<Vec<_>>(), texts);
        assert!(turn.todo.is_empty());
        assert_eq!(turn.end.is_none(), has_child);
        assert_eq!(turn.status["subworkflows"].is_object(), has_child);
        bench.same_after_restart("root", &turn).await;
        assert_eq!(client.calls(), texts.len());
    }
}
