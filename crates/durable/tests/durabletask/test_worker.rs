//! The names of agents on one worker.

use std::sync::Arc;

use agent_framework_durable::{DurableAgent, Tasks};
use agent_framework_workflows::WorkflowBuilder;

use crate::bench::{pass, single};
use crate::host::Plain;
use crate::registered::{agent, configure, node, outer, runs, steps, workflow};

fn add(tasks: &mut Tasks, name: &str) {
    let agent = DurableAgent::new(agent(name)).unwrap();
    agent.register(tasks).unwrap();
}

mod test_durable_ai_agent_worker_registration {
    use super::*;

    #[test]
    fn test_add_agent_accepts_agent_with_name() {
        let mut tasks = Tasks::new();
        add(&mut tasks, "test_agent");
        assert_eq!(tasks.names().entities, ["dafx-test_agent"]);
    }

    /// The id of an agent without a name is random, so it is no name for the scheduler.
    #[test]
    fn test_add_agent_rejects_agent_without_name() {
        let error = DurableAgent::new(Arc::new(Plain::say("hi").without_name())).unwrap_err();
        assert!(error.message().contains("name"), "{error}");
    }

    #[test]
    fn test_add_agent_rejects_empty_name() {
        let error = DurableAgent::new(agent("")).unwrap_err();
        assert!(error.message().contains("name"), "{error}");
    }

    #[test]
    fn test_add_agent_rejects_duplicate_names() {
        let mut tasks = Tasks::new();
        add(&mut tasks, "test_agent");
        // The scheduler does not look at the case of a name.
        for name in ["test_agent", "Test_Agent"] {
            let second = DurableAgent::new(agent(name)).unwrap();
            let error = second.register(&mut tasks).unwrap_err();
            assert!(error.message().contains("there already"), "{error}");
        }
        assert_eq!(tasks.names().entities, ["dafx-test_agent"]);
    }

    #[test]
    fn test_registered_agent_names_tracks_multiple_agents() {
        let mut tasks = Tasks::new();
        let names = ["agent1", "agent2", "agent3"];
        for name in names {
            add(&mut tasks, name);
        }
        let wanted = names.map(|name| format!("dafx-{name}"));
        assert_eq!(tasks.names().entities, wanted);
    }
}

mod test_durable_ai_agent_worker_workflow {
    use super::*;

    #[test]
    fn test_add_agent_with_entity_id_registers_under_override() {
        let mut tasks = Tasks::new();
        let agent = DurableAgent::named("node-7", agent("test_agent")).unwrap();
        agent.register(&mut tasks).unwrap();
        assert_eq!(tasks.names().entities, ["dafx-node-7"]);
    }

    #[test]
    fn test_configure_workflow_registers_agent_entity_by_executor_id() {
        let mut tasks = Tasks::new();
        let step = node("custom-executor-id", "Reviewer");
        configure(&mut tasks, &single("review", &step)).unwrap();
        assert_eq!(tasks.names().entities, ["dafx-review-custom-executor-id"]);
        assert_eq!(runs(&tasks), ["dafx-review"]);
    }

    #[test]
    fn test_configure_workflow_registers_non_agent_executor_as_activity() {
        let mut tasks = Tasks::new();
        configure(&mut tasks, &single("route", &pass("router-node"))).unwrap();
        assert_eq!(tasks.names().entities.len(), 0);
        assert_eq!(steps(&tasks), ["dafx-route-router-node"]);
        assert_eq!(runs(&tasks), ["dafx-route"]);
    }
}

mod test_multi_workflow_registration {
    use super::*;

    #[test]
    fn test_two_workflows_reusing_executor_id_do_not_collide() {
        let mut tasks = Tasks::new();
        configure(&mut tasks, &workflow("orders", "assistant")).unwrap();
        configure(&mut tasks, &workflow("billing", "assistant")).unwrap();
        let mut entities = tasks.names().entities;
        entities.sort();
        assert_eq!(
            entities,
            ["dafx-billing-assistant", "dafx-orders-assistant"]
        );
        assert_eq!(runs(&tasks), ["dafx-billing", "dafx-orders"]);
    }

    #[test]
    fn test_registers_one_orchestrator_per_workflow() {
        let mut tasks = Tasks::new();
        configure(&mut tasks, &workflow("orders", "a")).unwrap();
        configure(&mut tasks, &workflow("billing", "b")).unwrap();
        assert_eq!(runs(&tasks), ["dafx-billing", "dafx-orders"]);
    }

    #[test]
    fn test_rejects_duplicate_workflow_name() {
        let mut tasks = Tasks::new();
        configure(&mut tasks, &workflow("orders", "a")).unwrap();
        let error = configure(&mut tasks, &workflow("orders", "b")).unwrap_err();
        assert!(error.contains("dafx-orders"), "{error}");
        assert_eq!(tasks.names().entities, ["dafx-orders-a"]);
    }

    /// The scheduler does not look at the case of a name.
    #[test]
    fn test_rejects_case_insensitive_duplicate_workflow_name() {
        let mut tasks = Tasks::new();
        configure(&mut tasks, &workflow("orders", "a")).unwrap();
        let error = configure(&mut tasks, &workflow("Orders", "b")).unwrap_err();
        assert!(error.contains("dafx-Orders"), "{error}");
        assert_eq!(tasks.names().entities, ["dafx-orders-a"]);
    }

    #[test]
    fn test_rejects_auto_generated_workflow_name() {
        let step = node("a", "Assistant");
        let unnamed = WorkflowBuilder::new(&step).build().unwrap();
        let error = configure(&mut Tasks::new(), &unnamed).unwrap_err();
        assert!(error.contains("name"), "{error}");
    }

    #[test]
    fn test_rejects_invalid_workflow_name() {
        let error = configure(&mut Tasks::new(), &workflow("has space", "a")).unwrap_err();
        assert!(error.contains("name"), "{error}");
    }
}

mod test_subworkflow_registration {
    use super::*;

    fn nested() -> Tasks {
        let mut tasks = Tasks::new();
        let inner = workflow("inner", "agent_node");
        configure(&mut tasks, &outer("outer", &[("sub", inner)])).unwrap();
        tasks
    }

    #[test]
    fn test_nested_workflow_registers_both_orchestrations() {
        assert_eq!(runs(&nested()), ["dafx-inner", "dafx-outer"]);
    }

    #[test]
    fn test_nested_workflow_registers_inner_agent_scoped() {
        assert_eq!(nested().names().entities, ["dafx-inner-agent_node"]);
    }

    #[test]
    fn test_subworkflow_node_not_registered_as_activity() {
        assert_eq!(steps(&nested()), ["dafx-outer-router"]);
    }

    #[test]
    fn test_shared_subworkflow_registered_once() {
        let mut tasks = Tasks::new();
        let inner = workflow("inner", "agent_node");
        let outer = outer("outer", &[("sub_a", inner.clone()), ("sub_b", inner)]);
        configure(&mut tasks, &outer).unwrap();
        assert_eq!(runs(&tasks), ["dafx-inner", "dafx-outer"]);
    }

    #[test]
    fn test_nested_workflow_with_invalid_name_is_rejected() {
        let mut tasks = Tasks::new();
        let inner = workflow("has space", "agent_node");
        let error = configure(&mut tasks, &outer("outer", &[("sub", inner)])).unwrap_err();
        assert!(error.contains("name"), "{error}");
        assert_eq!(tasks.names().entities.len() + runs(&tasks).len(), 0);
    }

    #[test]
    fn test_different_subworkflow_sharing_a_name_is_rejected() {
        let inner = ["agent_node", "other_node"].map(|step| workflow("shared", step));
        let [first, second] = inner;
        let outer = outer("outer", &[("a", first), ("b", second)]);
        let error = configure(&mut Tasks::new(), &outer).unwrap_err();
        assert!(error.contains("different workflows"), "{error}");
    }

    /// A refused workflow leaves nothing on the worker, so a corrected one can come.
    #[test]
    fn test_cross_registration_nested_collision_is_atomic() {
        let mut tasks = Tasks::new();
        let shared = workflow("shared", "agent_node");
        let first = outer("first", &[("sub", shared.clone())]);
        configure(&mut tasks, &first).unwrap();
        let before = tasks.names();
        let second = outer("second", &[("sub", workflow("shared", "other_node"))]);
        let error = configure(&mut tasks, &second).unwrap_err();
        assert!(error.contains("dafx-shared"), "{error}");
        assert_eq!(tasks.names(), before);
        let second = outer("second", &[("sub", shared)]);
        configure(&mut tasks, &second).unwrap();
        assert_eq!(runs(&tasks), ["dafx-first", "dafx-second", "dafx-shared"]);
    }

    #[test]
    fn test_executor_id_with_reserved_separator_is_rejected() {
        let error = configure(&mut Tasks::new(), &workflow("orders", "bad~id")).unwrap_err();
        assert!(error.contains('~'), "{error}");
    }
}
