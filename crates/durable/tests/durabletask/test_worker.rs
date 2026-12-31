//! The names of agents on one worker.

use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_durable::{DurableAgent, Tasks};

use crate::host::Plain;

fn agent(name: &str) -> Arc<dyn Agent> {
    Arc::new(Plain::say("hi").named(name))
}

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
}
