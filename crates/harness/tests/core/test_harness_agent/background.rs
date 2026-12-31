//! Agents for the background.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Agent;
use agent_framework_harness::BackgroundAgentsProvider;
use serde_json::json;

use crate::background::Worker;
use crate::harness::{harness, ids, instructions, offered, talk};
use crate::talk::call;

fn helper() -> Vec<Arc<dyn Agent>> {
    vec![Arc::new(
        Worker::new("Helper").description("A helper agent"),
    )]
}

#[test]
fn test_create_harness_agent_no_background_agents_by_default() {
    assert!(!ids(&harness().build().unwrap()).contains(&"background_agents"));
}

#[test]
fn test_create_harness_agent_adds_background_agents_provider() {
    let agent = harness().background_agents(helper()).build().unwrap();
    assert!(ids(&agent).contains(&"background_agents"));
}

#[tokio::test]
async fn test_create_harness_agent_background_agents_custom_instructions() {
    let text = "## Custom\n\nUse agents wisely.\n\n{background_agents}";
    let provider = BackgroundAgentsProvider::new(helper()).unwrap();
    let talk = talk(|harness| harness.background(provider.with_instructions(text)));
    talk.says("ok").goes("Go").await;
    let text = instructions(&talk.client);
    assert!(
        text.contains("## Custom") && text.contains("Helper"),
        "{text}"
    );
    assert!(offered(&talk.client).contains(&"background_agents_start_task".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn test_create_harness_agent_background_agents_custom_wait_timeout() {
    let slow: Arc<dyn Agent> = Arc::new(Worker::slow("Helper"));
    let provider = BackgroundAgentsProvider::new([slow]).unwrap();
    let provider = provider.with_longest_wait(Duration::from_secs(12)).unwrap();
    let talk = talk(|harness| harness.background(provider));
    let start = json!({"agent_name": "Helper", "input": "job", "description": "job"});
    talk.calls([call("1", "background_agents_start_task", start)]);
    let wait = json!({"task_ids": [1]});
    let name = "background_agents_wait_for_first_completion";
    talk.calls([call("2", name, wait)]);
    let begin = tokio::time::Instant::now();
    talk.says("done").goes("Go").await;
    assert_eq!(begin.elapsed().as_secs(), 12);
}

#[test]
fn test_create_harness_agent_empty_background_agents_list() {
    let agent = harness().background_agents([]).build().unwrap();
    assert!(!ids(&agent).contains(&"background_agents"));
}
