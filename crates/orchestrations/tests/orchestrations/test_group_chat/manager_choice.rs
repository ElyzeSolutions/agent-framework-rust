//! Exactly one manager, and a new one for each workflow.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_orchestrations::{AgentManager, GroupChatBuilder, RoundRobinManager};

use super::{each_once, manager_agent};
use crate::common::{echo, outputs, pairs, streamed};

fn assert_refused(builder: &GroupChatBuilder, expected: &str) {
    let error = builder.build().unwrap_err();
    assert!(error.message().contains(expected), "{error}");
}

/// Counts how often the function for the manager runs.
fn counted() -> (GroupChatBuilder, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let builder = GroupChatBuilder::new([echo("agent"), echo("beta")]).manager(move || {
        count.fetch_add(1, Ordering::SeqCst);
        AgentManager::new(manager_agent())
    });
    (builder, calls)
}

#[test]
fn test_group_chat_builder_rejects_multiple_orchestrator_configurations() {
    let start = || GroupChatBuilder::new([echo("test")]);
    let both = start().select(each_once).manager_agent(manager_agent());
    assert_refused(&both, "Exactly one of");
    let made = start().manager(RoundRobinManager::new).select(each_once);
    assert_refused(&made, "Exactly one of");
}

#[test]
fn test_group_chat_builder_requires_exactly_one_orchestrator_option() {
    let none = GroupChatBuilder::new([echo("test")]);
    assert_refused(&none, "No orchestrator has been configured");
    let two = none.select(each_once).manager(RoundRobinManager::new);
    assert_refused(&two, "Exactly one of");
}

#[tokio::test]
async fn test_group_chat_with_orchestrator_factory_returning_chat_agent() {
    let (builder, calls) = counted();
    let workflow = builder.build().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let events = streamed(workflow.run("coordinate task".to_owned())).await;
    let expected = [("manager_agent", "agent manager final")];
    assert_eq!(outputs(&events), pairs(&expected));
}

#[test]
fn test_group_chat_with_orchestrator_factory_returning_base_orchestrator() {
    let builder = GroupChatBuilder::new([echo("alpha")]).manager(RoundRobinManager::new);
    let workflow = builder
        .orchestrator_id("custom_orchestrator")
        .build()
        .unwrap();
    assert!(workflow.graph().executor("custom_orchestrator").is_some());
}

#[test]
fn test_group_chat_orchestrator_factory_reusable_builder() {
    let (builder, calls) = counted();
    let (one, two) = (builder.build().unwrap(), builder.build().unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let one = one.graph().executor("manager_agent").unwrap();
    assert!(!one.is_same(two.graph().executor("manager_agent").unwrap()));
}
