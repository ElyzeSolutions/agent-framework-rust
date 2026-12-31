//! What a worker gets for a workflow.

use agent_framework_durable::{DurableWorkflow, Tasks};
use agent_framework_workflows::{Executor, SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{model, node, pass, single};

/// The names that the worker has now, in the order of the alphabet.
fn names(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Vec<String> {
    let mut tasks = Tasks::new();
    let workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
    workflow.register(&mut tasks).unwrap();
    all(&tasks)
}

fn all(tasks: &Tasks) -> Vec<String> {
    let names = tasks.names();
    let others = names.activities.into_iter().chain(names.orchestrations);
    let mut names: Vec<String> = names.entities;
    names.extend(others.map(|task| task.name));
    names.sort();
    names
}

fn inside(id: &str, inner: &Workflow) -> Executor {
    SubWorkflow::new(id, inner).build().unwrap()
}

fn two(name: &str, first: &Executor, second: &Executor) -> Workflow {
    let start = pass("start");
    let build = WorkflowBuilder::new(&start).name(name);
    build.fan_out(&start, [first, second]).build().unwrap()
}

mod test_plan_workflow_registration {
    use super::{inside, model, names, node, pass, single, two};

    #[test]
    fn test_agent_executor_classified_as_entity() {
        let make = || single("orders", &node("reviewer-node", &model(&[])));
        assert_eq!(names(make), ["dafx-orders", "dafx-orders-reviewer-node"]);
    }

    #[test]
    fn test_non_agent_executor_classified_as_activity() {
        assert_eq!(
            names(|| single("orders", &pass("router-node"))),
            ["dafx-orders", "dafx-orders-router-node"]
        );
    }

    #[tokio::test]
    async fn test_mixed_executors_are_partitioned() {
        let make = || {
            two(
                "orders",
                &node("agent-node", &model(&["yes"])),
                &pass("router"),
            )
        };
        let mut bench = crate::bench::Bench::new(make);
        bench.run("orders", "root", serde_json::json!("go")).await;
        assert_eq!(bench.steps, ["dafx-orders-start", "dafx-orders-router"]);
        let entities: Vec<&str> = bench
            .asked
            .iter()
            .map(|(entity, _)| entity.as_str())
            .collect();
        assert_eq!(entities, ["@dafx-orders-agent-node@root"]);
    }

    #[test]
    fn test_agent_executor_id_is_preserved_when_distinct_from_name() {
        let make = || {
            let agent = crate::bench::agent("ReusedAgentName", &model(&[]));
            let node = agent_framework_workflows::AgentExecutor::new(agent);
            single("orders", &node.id("custom-executor-id").build().unwrap())
        };
        assert_eq!(
            names(make),
            ["dafx-orders", "dafx-orders-custom-executor-id"]
        );
    }

    #[test]
    fn test_subworkflow_executor_classified_separately() {
        let make = || {
            let inner = single("inner", &pass("leaf"));
            two("outer", &inside("sub-node", &inner), &pass("router"))
        };
        // The executor of the inner workflow is no step of its own.
        assert_eq!(
            names(make),
            [
                "dafx-inner",
                "dafx-inner-leaf",
                "dafx-outer",
                "dafx-outer-router",
                "dafx-outer-start"
            ]
        );
    }
}

mod test_collect_hosted_workflows {
    use super::{DurableWorkflow, Tasks, Workflow, all, inside, names, pass, single, two};

    fn refused(make: impl Fn() -> Workflow + Send + Sync + 'static) -> String {
        let mut tasks = Tasks::new();
        let workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
        let error = workflow.register(&mut tasks).unwrap_err().to_string();
        assert_eq!(all(&tasks), [""; 0]);
        error
    }

    #[test]
    fn test_single_workflow_yields_itself() {
        assert_eq!(
            names(|| single("solo", &pass("node"))),
            ["dafx-solo", "dafx-solo-node"]
        );
    }

    #[test]
    fn test_dedupes_shared_subworkflow_by_name() {
        let make = || {
            let inner = single("shared", &pass("leaf"));
            two("outer", &inside("a", &inner), &inside("b", &inner))
        };
        let expected = [
            "dafx-outer",
            "dafx-outer-start",
            "dafx-shared",
            "dafx-shared-leaf",
        ];
        assert_eq!(names(make), expected);
        // Two outer workflows can have the same one inside, too.
        let mut tasks = Tasks::new();
        for name in ["one", "two"] {
            let make = move || {
                let inner = single("shared", &pass("leaf"));
                Ok(single(name, &inside("sub", &inner)))
            };
            DurableWorkflow::new(make)
                .unwrap()
                .register(&mut tasks)
                .unwrap();
        }
        assert_eq!(
            all(&tasks),
            ["dafx-one", "dafx-shared", "dafx-shared-leaf", "dafx-two"]
        );
    }

    #[test]
    fn test_walks_multiple_levels() {
        let make = || {
            let leaf = single("leaf_wf", &pass("x"));
            let middle = single("mid_wf", &inside("l", &leaf));
            single("top_wf", &inside("m", &middle))
        };
        assert_eq!(
            names(make),
            [
                "dafx-leaf_wf",
                "dafx-leaf_wf-x",
                "dafx-mid_wf",
                "dafx-top_wf"
            ]
        );
    }

    #[test]
    fn test_rejects_two_different_workflows_sharing_a_name() {
        let error = refused(|| {
            let (one, two_) = (single("shared", &pass("x")), single("shared", &pass("y")));
            two("outer", &inside("a", &one), &inside("b", &two_))
        });
        assert!(
            error.contains("Two different workflows have the name 'shared'"),
            "{error}"
        );
    }

    #[test]
    fn test_rejects_case_insensitive_name_collision() {
        let error = refused(|| {
            let (one, two_) = (single("shared", &pass("x")), single("Shared", &pass("x")));
            two("outer", &inside("a", &one), &inside("b", &two_))
        });
        assert!(
            error.contains("Two different workflows have the name"),
            "{error}"
        );
    }
}
